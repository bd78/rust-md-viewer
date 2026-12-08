//! Python-Markdown's list indentation, rewritten into a form pulldown-cmark reads the same
//! way: a list item's nested blocks need 4 spaces (a tab), so a marker indented 1 to 3
//! spaces is a sibling item, and a block indented less than 4 spaces after a blank line
//! ends the list. Nested blocks are re-indented to the item's content column.

use super::{
    closes_fence, content_column, dedent, ends_html_block, opens_fence, opens_html_block,
    LIST_ITEM, MAX_ADMONITION_DEPTH,
};
use regex::Regex;
use std::borrow::Cow;
use std::sync::LazyLock;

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
    // The content column of the current list's last item and the list's marker (`-`, `*`,
    // `+`, or `.` for an ordered list), while in a list.
    let mut item: Option<(usize, char)> = None;
    // In a raw HTML block: the end markers of CommonMark's types 1 to 5, or `None` for one
    // that ends at a blank line.
    let mut html: Option<Option<&[&str]>> = None;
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
            continue;
        }
        if let Some(open) = opens_fence(line) {
            fence = Some(open);
            push(out, line);
            after_blank = false;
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
        if !indented && after_blank && starts_html(line) {
            let ends = opens_html_block(line);
            if !ends.is_some_and(|ends| ends_html_block(line, ends)) {
                html = Some(ends);
            }
            item = None;
            push(out, line);
            after_blank = false;
            continue;
        }
        let paren = !indented && is_paren_item(line);
        let line = if indented {
            Cow::Borrowed(line)
        } else if let Some(m) = LIST_ITEM
            .as_ref()
            .filter(|_| !is_thematic_break(line))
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
        } else if after_blank && item.is_some() {
            // A paragraph after a blank line, indented less than 4 spaces, ends the list.
            item = None;
            Cow::Borrowed(line.trim_start_matches(' '))
        } else {
            if after_blank || is_atx_heading(line) || is_thematic_break(line) {
                item = None;
            }
            Cow::Borrowed(line)
        };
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
}
