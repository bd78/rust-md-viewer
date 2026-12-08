//! Python-Markdown's admonitions and abbreviation definitions, rewritten in the source
//! before it is parsed.

use super::abbr::Abbreviations;
use super::lines::{
    closes_fence, dedent, ends_html_block, opens_fence, opens_html_block, quote_content, LIST_ITEM,
    MAX_ADMONITION_DEPTH,
};
use super::{inline_events, lists};
use crate::html;
use pulldown_cmark::{html as cmark_html, RefDefs};
use regex::Regex;
use std::sync::LazyLock;

/// admonition.py's `RE`, for one line.
static ADMONITION: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r#"^!!! ?([\w\-]+(?: +[\w\-]+)*)(?: +"(.*?)")? *$"#).ok());

/// abbr.py's `AbbrBlockprocessor.RE`, for one line (the title may be on the next line).
static ABBR_DEF: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"^\*\[([^\\]*?)\] ?: *(.*)$").ok());

/// Rewrites Python-Markdown's `!!! type "Title"` admonitions (4-space body) into the HTML
/// admonition.py builds, with the body left as Markdown between raw `<div>` lines, and blanks
/// out `*[ABBR]: title` definitions, pushing them to `defs`. Lines in fenced code and in raw
/// HTML blocks are kept. `titles` (abbreviations and the document's link definitions) is
/// `None` in the pass that only collects definitions.
/// Returns the text and the fence (character, length) still open at its end.
///
/// Block quotes and the blocks of a list item that follow a blank line (4-space indent, as
/// Python-Markdown's ListIndentProcessor) are processed too, without their prefix, and so
/// is an item that starts with an admonition (`- !!! note`).
pub(super) fn preprocess(
    text: &str,
    depth: usize,
    titles: Option<(&Abbreviations, &RefDefs)>,
    defs: &mut Vec<(String, String)>,
) -> (String, Option<(char, usize)>) {
    let lines: Vec<&str> = text.lines().collect();
    let mut out = String::with_capacity(text.len());
    let mut fence: Option<(char, usize)> = None;
    // A fence opened in a list item may close at any indent.
    let mut fence_in_list = false;
    // Whether a list item is being read.
    let mut in_list = false;
    let mut after_blank = false;
    let mut html: Option<&[&str]> = None;
    let mut i = 0;
    while let Some(&line) = lines.get(i) {
        i += 1;
        let blank = line.trim().is_empty();
        let list_item = LIST_ITEM.as_ref().and_then(|re| re.find(line));
        if fence.is_none() && !blank {
            if list_item.is_some() {
                in_list = true;
            } else if (after_blank && dedent(line).is_none()) || lists::is_atx_heading(line) {
                // A heading ends the list even with no blank line (as in `lists`).
                in_list = false;
            }
        }
        after_blank = blank;
        if let Some((ch, len)) = fence {
            let closing = if fence_in_list {
                line.trim_start()
            } else {
                line
            };
            if closes_fence(closing, ch, len) {
                fence = None;
            }
        } else if let Some(ends) = html {
            if ends_html_block(line, ends) {
                html = None;
            }
        } else if let Some(open) = opens_fence(line) {
            fence = Some(open);
            fence_in_list = false;
        } else if let Some(open) = in_list
            .then(|| opens_fence(line.get(list_item.map_or(0, |m| m.end())..)?.trim_start()))
            .flatten()
        {
            fence = Some(open);
            fence_in_list = true;
        } else if quote_content(line).is_some() && depth < MAX_ADMONITION_DEPTH {
            let start = i - 1;
            let mut inner = String::new();
            while let Some(content) = lines.get(i - 1).and_then(|l| quote_content(l)) {
                inner.push_str(content);
                inner.push('\n');
                i += 1;
            }
            i -= 1;
            if inner.contains("!!!") || inner.contains("*[") {
                let (body, _) = preprocess(&inner, depth + 1, titles, defs);
                for l in body.trim_end_matches('\n').lines() {
                    out.push('>');
                    if !l.is_empty() {
                        out.push(' ');
                        out.push_str(l);
                    }
                    out.push('\n');
                }
            } else {
                for l in lines.get(start..i).unwrap_or_default() {
                    out.push_str(l);
                    out.push('\n');
                }
            }
            continue;
        } else if in_list && blank && depth < MAX_ADMONITION_DEPTH {
            // The indented blocks after this blank line belong to the list item.
            let first = i;
            let mut end = i;
            for (j, l) in lines.iter().enumerate().skip(i) {
                if !l.trim().is_empty() && dedent(l).is_none() {
                    break;
                }
                if !l.trim().is_empty() {
                    end = j + 1;
                }
            }
            let region = lines.get(i..end).unwrap_or_default();
            if region.iter().any(|l| l.contains("!!!") || l.contains("*[")) {
                let inner: String = region
                    .iter()
                    .map(|l| format!("{}\n", dedent(l).unwrap_or("")))
                    .collect();
                let (body, _) = preprocess(&inner, depth + 1, titles, defs);
                out.push('\n');
                for l in body.trim_end_matches('\n').lines() {
                    if !l.is_empty() {
                        // Python-Markdown's 4 spaces; `lists` maps them to the content column.
                        out.push_str("    ");
                        out.push_str(l);
                    }
                    out.push('\n');
                }
            } else {
                // Copied whole, so the next blank line in it does not scan it again.
                out.push('\n');
                for l in region {
                    out.push_str(l);
                    out.push('\n');
                }
            }
            i = end;
            // Blank lines with nothing indented after them are copied here, one scan for the run.
            if end == first {
                while lines.get(i).is_some_and(|l| l.trim().is_empty()) {
                    out.push('\n');
                    i += 1;
                }
            }
            continue;
        } else if let Some(item) = list_item.filter(|m| {
            depth < MAX_ADMONITION_DEPTH
                && ADMONITION
                    .as_ref()
                    .zip(line.get(m.end()..))
                    .is_some_and(|(re, rest)| re.is_match(rest))
        }) {
            // `- !!! note`: the item's content, as Python-Markdown's list processor gives it to
            // admonition.py. Its first block keeps its indent; later indented blocks lose 4.
            let mut inner = format!("{}\n", line.get(item.end()..).unwrap_or_default());
            let mut first_block = true;
            let mut end = i;
            for (j, l) in lines.iter().enumerate().skip(i) {
                if l.trim().is_empty() {
                    first_block = false;
                    continue;
                }
                let Some(dedented) = dedent(l) else { break };
                for _ in end..j {
                    inner.push('\n');
                }
                inner.push_str(if first_block { l } else { dedented });
                inner.push('\n');
                end = j + 1;
            }
            i = end;
            let (body, _) = preprocess(&inner, depth + 1, titles, defs);
            // One space after the marker: a wider gap would make the `<div>` line code.
            out.push_str(item.as_str().trim_end());
            out.push(' ');
            for (n, l) in body.trim_end_matches('\n').lines().enumerate() {
                if n > 0 && !l.is_empty() {
                    // Python-Markdown's 4 spaces; `lists` maps them to the content column.
                    out.push_str("    ");
                }
                out.push_str(l);
                out.push('\n');
            }
            // The raw `</div>` block ends only at a blank line.
            out.push('\n');
            after_blank = true;
            continue;
        } else if let Some(ends) = opens_html_block(line) {
            if !ends_html_block(line, ends) {
                html = Some(ends);
            }
        } else if let Some(caps) = ABBR_DEF.as_ref().and_then(|re| re.captures(line)) {
            let group = |n| caps.get(n).map_or("", |m| m.as_str());
            let abbr = group(1).trim();
            let mut title = group(2).trim();
            let mut used = 1;
            if title.is_empty() {
                // fenced_code.py takes a fence out of the block first: never a title.
                if let Some(next) = lines.get(i).filter(|l| opens_fence(l).is_none()) {
                    title = next.trim();
                    used = 2;
                }
            }
            if !abbr.is_empty() && !title.is_empty() {
                defs.push((abbr.to_string(), title.to_string()));
                // A blank line, as abbr.py splits the block around the definition.
                for _ in 0..used {
                    out.push('\n');
                }
                i += used - 1;
                continue;
            }
        } else if let Some(caps) = ADMONITION
            .as_ref()
            .filter(|_| depth < MAX_ADMONITION_DEPTH)
            .and_then(|re| re.captures(line))
        {
            let class = caps
                .get(1)
                .map_or("", |m| m.as_str())
                .to_lowercase()
                .split(' ')
                .filter(|w| !w.is_empty())
                .collect::<Vec<_>>()
                .join(" ");
            // The body: indented and blank lines, without the trailing blank ones.
            let mut end = i;
            for (j, l) in lines.iter().enumerate().skip(i) {
                if !l.trim().is_empty() && dedent(l).is_none() {
                    break;
                }
                if !l.trim().is_empty() {
                    end = j + 1;
                }
            }
            let body: String = lines
                .get(i..end)
                .unwrap_or_default()
                .iter()
                .map(|l| format!("{}\n", dedent(l).unwrap_or("")))
                .collect();
            i = end;
            let (inner, open) = preprocess(&body, depth + 1, titles, defs);

            out.push_str(&format!(
                "<div class=\"admonition {}\">\n",
                html::escape(&class)
            ));
            let title = match caps.get(2).map(|m| m.as_str()) {
                None => {
                    let first = class.split(' ').next().unwrap_or("");
                    let mut chars = first.chars();
                    Some(
                        chars
                            .next()
                            .map(|c| c.to_uppercase().chain(chars).collect::<String>())
                            .unwrap_or_default(),
                    )
                }
                Some("") => None,
                Some(t) => Some(t.to_string()),
            };
            if let (Some(title), Some((abbreviations, refs))) = (title, titles) {
                out.push_str("<p class=\"admonition-title\">");
                out.push_str(&render_title(&title, abbreviations, refs));
                out.push_str("</p>\n");
            }
            out.push('\n');
            out.push_str(&inner);
            if let Some((ch, len)) = open {
                out.extend(std::iter::repeat_n(ch, len));
                out.push('\n');
            }
            // Blank lines so neither the body nor what follows runs into the raw `</div>`.
            out.push_str("\n</div>\n\n");
            continue;
        }
        out.push_str(line);
        out.push('\n');
    }
    (out, fence)
}

/// A title is inline Markdown, as admonition.py's `p.text`. One that pulldown-cmark reads as
/// another block (`# x`, `- x`, raw HTML) stays plain text.
fn render_title(title: &str, abbreviations: &Abbreviations, refs: &RefDefs) -> String {
    render_inline(title, abbreviations, refs).unwrap_or_else(|| html::escape(title))
}

/// `text` as inline Markdown, with the document's link definitions; `None` when pulldown-cmark
/// reads it as anything but one paragraph.
fn render_inline(text: &str, abbreviations: &Abbreviations, refs: &RefDefs) -> Option<String> {
    let inner = inline_events(text, refs)?;
    let mut out = String::new();
    cmark_html::push_html(&mut out, abbreviations.apply(inner).into_iter());
    Some(out)
}
