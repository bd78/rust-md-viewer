use crate::html;
use pulldown_cmark::{html as cmark_html, CodeBlockKind, Event, Options, Parser, Tag, TagEnd};
use regex::{Captures, Regex};
use std::collections::HashSet;
use std::sync::LazyLock;
use syntect::parsing::SyntaxSet;

static SYNTAX_SET: LazyLock<SyntaxSet> = LazyLock::new(SyntaxSet::load_defaults_newlines);

/// Class names on highlighted code; page.rs builds its colour rules with the same style.
pub const CLASS_STYLE: syntect::html::ClassStyle = syntect::html::ClassStyle::Spaced;

fn is_tag_boundary(c: char) -> bool {
    " \t\n\x0C\r/>".contains(c)
}

static RAW_META: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new(r"(?i)<meta").ok());

static NAMED_TAG: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"(?i)<(img|form|embed|iframe|object)").ok());

static TASK_ITEM: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"(?i)<li>(\s*)\[([ xX])\]\s+").ok());

static SCRIPT_TAG: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"(?si)<script[^>]*>.*?</script>").ok());

pub fn render_markdown(text: &str) -> (String, String) {
    // T2.1: Disable smart punctuation and strikethrough to match Python-Markdown dialect exactly
    let mut options = Options::ENABLE_TABLES
        .union(Options::ENABLE_FOOTNOTES)
        .union(Options::ENABLE_TASKLISTS)
        .union(Options::ENABLE_DEFINITION_LIST)
        .union(Options::ENABLE_HEADING_ATTRIBUTES);
    options.remove(Options::ENABLE_SMART_PUNCTUATION);
    options.remove(Options::ENABLE_STRIKETHROUGH);

    // First pass: collect explicit heading IDs so generated ones never collide.
    let reserved_ids: HashSet<String> = Parser::new_ext(text, options)
        .filter_map(|ev| match ev {
            Event::Start(Tag::Heading { id, .. }) => id.map(|s| s.to_string()),
            _ => None,
        })
        .collect();

    let parser = Parser::new_ext(text, options);

    let mut events = Vec::new();
    let mut toc_entries = Vec::new();
    let mut current_heading_level = 0;
    let mut current_heading_id = String::new();
    let mut current_heading_text = String::new();
    let mut in_heading = false;
    let mut heading_counter = 0;

    let mut iter = parser.into_iter();
    while let Some(event) = iter.next() {
        match event {
            Event::Start(Tag::Heading {
                level,
                id,
                classes,
                attrs,
                ..
            }) => {
                let lvl = level as u32;
                let resolved_id = if let Some(explicit) = id.as_ref() {
                    explicit.to_string()
                } else {
                    // Generate an ID that does not collide with any explicit one.
                    loop {
                        heading_counter += 1;
                        let candidate = format!("heading-{}", heading_counter);
                        if !reserved_ids.contains(&candidate) {
                            break candidate;
                        }
                    }
                };

                if (2..=4).contains(&lvl) {
                    current_heading_level = lvl;
                    current_heading_id = resolved_id.clone();
                    current_heading_text = String::new();
                    in_heading = true;
                }
                events.push(Event::Start(Tag::Heading {
                    level,
                    id: Some(resolved_id.into()),
                    classes,
                    attrs,
                }));
            }
            Event::End(TagEnd::Heading(level)) => {
                if in_heading {
                    toc_entries.push((
                        current_heading_level,
                        current_heading_id.clone(),
                        current_heading_text.clone(),
                    ));
                    in_heading = false;
                }
                events.push(Event::End(TagEnd::Heading(level)));
            }
            Event::Text(ref t) if in_heading => {
                current_heading_text.push_str(t);
                events.push(event);
            }
            Event::Code(ref t) if in_heading => {
                current_heading_text.push_str(t);
                events.push(event);
            }
            Event::InlineMath(ref t) | Event::DisplayMath(ref t) if in_heading => {
                current_heading_text.push_str(t);
                events.push(event);
            }
            Event::Start(Tag::CodeBlock(ref kind)) => {
                let lang_str = match kind {
                    CodeBlockKind::Fenced(lang) => {
                        let info = lang.as_ref();
                        info.split_whitespace().next().unwrap_or("")
                    }
                    CodeBlockKind::Indented => "",
                };
                let mut code = String::new();
                for next_event in iter.by_ref() {
                    match next_event {
                        Event::Text(t) => code.push_str(&t),
                        Event::End(TagEnd::CodeBlock) => break,
                        _ => {}
                    }
                }
                if lang_str == "mermaid" {
                    events.push(Event::Html(mermaid_block(&code).into()));
                } else if lang_str.is_empty()
                    || code.len() > 1_000_000
                    || code.lines().any(|l| l.len() > 100_000)
                {
                    let escaped = html::escape(&code);
                    let block_html = format!(
                        r#"<div class="codehilite"><pre><span></span><code>{}</code></pre></div>"#,
                        escaped
                    );
                    events.push(Event::Html(block_html.into()));
                } else {
                    let syntax = SYNTAX_SET
                        .find_syntax_by_token(lang_str)
                        .unwrap_or_else(|| SYNTAX_SET.find_syntax_plain_text());
                    let mut html_generator =
                        syntect::html::ClassedHTMLGenerator::new_with_class_style(
                            syntax,
                            &SYNTAX_SET,
                            CLASS_STYLE,
                        );
                    let mut highlighted = Ok(());
                    for line in code.lines() {
                        let line_with_nl = format!("{}\n", line);
                        if html_generator
                            .parse_html_for_line_which_includes_newline(&line_with_nl)
                            .is_err()
                        {
                            highlighted = Err(());
                            break;
                        }
                    }
                    let block_html = match highlighted {
                        Ok(()) => {
                            let html_output = html_generator.finalize();
                            format!(
                                r#"<div class="codehilite"><pre><span></span><code>{}</code></pre></div>"#,
                                html_output
                            )
                        }
                        Err(()) => {
                            let escaped = html::escape(&code);
                            format!(
                                r#"<div class="codehilite"><pre><span></span><code>{}</code></pre></div>"#,
                                escaped
                            )
                        }
                    };
                    events.push(Event::Html(block_html.into()));
                }
            }
            _ => {
                events.push(event);
            }
        }
    }

    let mut body = String::new();
    cmark_html::push_html(&mut body, events.into_iter());

    let toc = build_toc(&toc_entries);
    let body = post_process(&body);

    (body, toc)
}

/// Wraps mermaid source in the element mermaid.js looks for (markdown_render.py).
pub fn mermaid_block(source: &str) -> String {
    let escaped = html::escape(source.trim());
    format!(
        r#"<div class="mermaid-figure"><pre class="mermaid" data-src="{}">{}</pre></div>"#,
        escaped, escaped
    )
}

fn build_toc(entries: &[(u32, String, String)]) -> String {
    if entries.is_empty() {
        return String::new();
    }
    let mut out = String::from("<div class=\"toc\">\n<ul>\n");
    let mut current_level = 2;

    for (level, id, text) in entries {
        let level = *level;
        while current_level < level {
            out.push_str("<ul>\n");
            current_level += 1;
        }
        while current_level > level {
            out.push_str("</ul>\n");
            current_level -= 1;
        }
        out.push_str(&format!(
            "<li><a href=\"#{}\">{}</a></li>\n",
            html::escape(id),
            html::escape(text)
        ));
    }
    while current_level > 2 {
        out.push_str("</ul>\n");
        current_level -= 1;
    }
    out.push_str("</ul>\n</div>");
    out
}

fn post_process(html: &str) -> String {
    let html = _task_lists(html);
    let html = SCRIPT_TAG
        .as_ref()
        .map(|re| re.replace_all(&html, "").into_owned())
        .unwrap_or(html);

    // RAW_META lookahead replacement logic
    let mut out = String::new();
    let mut last_pos = 0;
    if let Some(re) = RAW_META.as_ref() {
        for caps in re.captures_iter(&html) {
            if let Some(m) = caps.get(0) {
                out.push_str(&html[last_pos..m.start()]);

                let next_char = html[m.end()..].chars().next().unwrap_or(' ');
                if is_tag_boundary(next_char) {
                    out.push_str("<meta http-equiv=\"\"");
                } else {
                    out.push_str(m.as_str());
                }
                last_pos = m.end();
            }
        }
    }
    out.push_str(&html[last_pos..]);

    _unname_tags(&out)
}

fn _task_lists(html: &str) -> String {
    TASK_ITEM
        .as_ref()
        .map(|re| {
            re.replace_all(html, |caps: &Captures| {
                let indent = &caps[1];
                let checked = if caps[2].to_lowercase() == "x" {
                    " checked"
                } else {
                    ""
                };
                format!(
                    "<li class=\"task-item\">{}<input type=\"checkbox\" disabled{}> ",
                    indent, checked
                )
            })
        })
        .unwrap_or(std::borrow::Cow::Borrowed(html))
        .into_owned()
}

/// Rename `name` (and `id` for `<object>`) attributes to `data-mdv-*`
/// on security-sensitive tags, preventing DOM clobbering.
/// Uses byte offsets throughout (O(N)); skips matches inside already-consumed regions.
fn _unname_tags(html_text: &str) -> String {
    let bytes = html_text.as_bytes();
    let len = bytes.len();
    let mut out = String::new();
    // Byte offset up to which input has been consumed.
    let mut pos: usize = 0;

    if let Some(re) = NAMED_TAG.as_ref() {
        for caps in re.captures_iter(html_text) {
            let Some(m) = caps.get(0) else { continue };

            // Skip matches that start inside already-consumed text (nested tags in attributes).
            if m.start() < pos {
                continue;
            }

            let m_end = m.end(); // byte offset just past the tag name

            // Boundary check: the char right after the tag name must be a tag boundary.
            let is_boundary = if m_end < len {
                // Tag names are ASCII so m_end is on a char boundary.
                let next_char = html_text[m_end..].chars().next().unwrap_or(' ');
                is_tag_boundary(next_char)
            } else {
                true
            };
            if !is_boundary {
                continue;
            }

            // Copy text from previous position up to (and including) the tag name.
            out.push_str(&html_text[pos..m_end]);

            let tag_name = caps
                .get(1)
                .map(|v| v.as_str().to_lowercase())
                .unwrap_or_default();
            let renamed: &[&str] = if tag_name == "object" {
                &["name", "id"]
            } else {
                &["name"]
            };

            let mut i = m_end;

            // Walk the attributes until we hit an unquoted `>` or end of input.
            // Quoted attribute values are consumed whole so `>` inside them is skipped.
            while i < len && bytes[i] != b'>' {
                let c = bytes[i];
                if b" \t\n\x0C\r/".contains(&c) {
                    out.push(c as char);
                    i += 1;
                    continue;
                }

                // Attribute name (ASCII).
                let mut j = i + 1;
                while j < len && !b" \t\n\x0C\r/>=\"".contains(&bytes[j]) {
                    j += 1;
                }
                let attr_name = &html_text[i..j];
                if renamed.contains(&attr_name.to_lowercase().as_str()) {
                    out.push_str("data-mdv-");
                }
                out.push_str(attr_name);
                i = j;

                // Optional whitespace then `=`.
                let mut k = i;
                while k < len && b" \t\n\x0C\r".contains(&bytes[k]) {
                    k += 1;
                }
                if k < len && bytes[k] == b'=' {
                    k += 1;
                    // Whitespace after `=`.
                    while k < len && b" \t\n\x0C\r".contains(&bytes[k]) {
                        k += 1;
                    }
                    if k < len && (bytes[k] == b'"' || bytes[k] == b'\'') {
                        let quote = bytes[k];
                        k += 1;
                        while k < len && bytes[k] != quote {
                            k += 1;
                        }
                        if k < len {
                            k += 1; // past closing quote
                        }
                    } else {
                        // Unquoted value.
                        while k < len && !b" \t\n\x0C\r>".contains(&bytes[k]) {
                            k += 1;
                        }
                    }
                    out.push_str(&html_text[i..k]);
                    i = k;
                }
            }
            // `i` is now on `>` or at end of input; leave `>` for the tail copy.
            pos = i;
        }
    }
    out.push_str(&html_text[pos..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_unname_tags() {
        let input = "<img name=\"foo\" src=\"bar.png\"><object id=\"obj\" name=\"objname\">";
        let expected =
            "<img data-mdv-name=\"foo\" src=\"bar.png\"><object data-mdv-id=\"obj\" data-mdv-name=\"objname\">";
        assert_eq!(_unname_tags(input), expected);
    }

    // Finding 4 regression: nested tags in attribute values must not panic or corrupt output.
    #[test]
    fn test_unname_tags_nested() {
        let input = r#"<img alt="<img>" src="x.png">"#;
        let result = _unname_tags(input);
        // The outer <img> is processed; the inner `<img>` inside quotes is data, not a tag.
        assert!(result.contains("src=\"x.png\""));
        // Must not panic and must produce valid output containing the closing `>`.
        assert!(result.ends_with('>'));
    }

    // Finding 1 regression: O(N) instead of O(N^2) -- no explicit timing, but the old code
    // used chars().count() per match; this exercises a long input to verify correctness.
    #[test]
    fn test_unname_tags_many_matches() {
        let input: String = (0..100)
            .map(|i| format!("<img name=\"n{}\" src=\"s{}.png\">", i, i))
            .collect();
        let result = _unname_tags(&input);
        assert_eq!(
            result.matches("data-mdv-name").count(),
            100,
            "all 100 name attrs should be renamed"
        );
    }

    // Finding 3 regression: multiline script tags must be removed.
    #[test]
    fn test_script_tag_multiline() {
        let input =
            "<p>hello</p><script type=\"text/javascript\">\nalert('xss');\n</script><p>world</p>";
        let result = post_process(input);
        assert!(
            !result.contains("<script"),
            "multiline script tag should be removed"
        );
        assert!(result.contains("<p>hello</p>"));
        assert!(result.contains("<p>world</p>"));
    }

    // Finding 5 regression: generated IDs must not collide with explicit ones.
    #[test]
    fn test_heading_ids_no_collision() {
        // The first heading has an explicit ID "heading-1"; the second has no explicit ID.
        // The generated ID for the second must skip "heading-1".
        let md = "## First {#heading-1}\n\n## Second\n";
        let (body, _toc) = render_markdown(md);
        assert!(body.contains("id=\"heading-1\""), "explicit ID preserved");
        // The generated ID must not also be "heading-1".
        let count = body.matches("id=\"heading-1\"").count();
        assert_eq!(count, 1, "heading-1 must appear exactly once");
        assert!(
            body.contains("id=\"heading-2\""),
            "generated ID should be heading-2 (skipping heading-1)"
        );
    }

    // Finding 2 regression: explicit heading IDs outside TOC levels are preserved.
    #[test]
    fn test_explicit_id_outside_toc_levels() {
        let md = "# Title {#my-title}\n\n## Section\n";
        let (body, _toc) = render_markdown(md);
        assert!(
            body.contains("id=\"my-title\""),
            "explicit ID on h1 (outside TOC levels 2-4) must be preserved"
        );
    }

    #[test]
    fn test_markdown_tables_and_footnotes() {
        let md = "| Header | Title |\n| --- | --- |\n| Cell 1 | Cell 2 |\n\nHere is a footnote[^1].\n\n[^1]: Footnote text.";
        let (body, _) = render_markdown(md);
        assert!(body.contains("<table>") || body.contains("<thead>"));
        assert!(body.contains("Cell 1"));
        assert!(body.contains("Footnote text") || body.contains("footnote"));
    }

    #[test]
    fn test_task_lists() {
        let input = "<li> [ ] task</li><li> [x] done</li>";
        let expected = "<li class=\"task-item\"> <input type=\"checkbox\" disabled> task</li><li class=\"task-item\"> <input type=\"checkbox\" disabled checked> done</li>";
        assert_eq!(_task_lists(input), expected);
    }

    #[test]
    fn test_render_markdown_basic() {
        let (body, _) = render_markdown("# Hello\n\nworld");
        assert!(body.contains("<h1") && body.contains("Hello"));
        assert!(body.contains("<p>world</p>") || body.contains("<p>\nworld\n</p>"));
    }

    #[test]
    fn test_code_highlighting_behavior() {
        // Unlabeled block stays plain with codehilite wrapper
        let (body1, _) = render_markdown("```\nlet x = 1;\n```");
        assert!(body1.contains(r#"<div class="codehilite"><pre><span></span><code>let x = 1;"#));

        // Labeled block uses classed highlighting
        let (body2, _) = render_markdown("```rust\nlet x = 1;\n```");
        assert!(body2.contains(r#"<div class="codehilite"><pre><span></span><code>"#));
        assert!(body2.contains("keyword")); // syntect produces keyword/ident classes
    }

    #[test]
    fn test_raw_html_snippets_pass_through() {
        let md = r#"
<p align="center">Centered</p>
<details>
<summary>Details</summary>
Content
</details>
<kbd>Ctrl</kbd>+<kbd>C</kbd>
<img src="img.png" width="100">
"#;
        let (body, _) = render_markdown(md);
        assert!(body.contains(r#"<p align="center">Centered</p>"#));
        assert!(body.contains("<details>"));
        assert!(body.contains("<summary>Details</summary>"));
        assert!(body.contains("<kbd>Ctrl</kbd>"));
        assert!(body.contains(r#"width="100""#));
    }
}
