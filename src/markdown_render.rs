use crate::html;
use pulldown_cmark::{
    html as cmark_html, CodeBlockKind, CowStr, Event, Options, Parser, Tag, TagEnd,
};
use regex::{Captures, Regex};
use std::collections::{HashMap, HashSet};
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
    let mut used_ids = reserved_ids;
    let mut id_counters = HashMap::new();
    let mut heading: Option<OpenHeading> = None;
    let mut image_depth = 0u32;

    let mut iter = parser.into_iter();
    while let Some(event) = iter.next() {
        if let Some(open) = heading.as_mut() {
            match event {
                Event::End(TagEnd::Heading(level)) => {
                    let OpenHeading {
                        id,
                        classes,
                        attrs,
                        inner,
                        name,
                    } = std::mem::take(open);
                    let name = collapse_whitespace(&name);
                    // An explicit `{#id}` wins and is kept as written, as toc.py does.
                    let id = match id {
                        Some(explicit) => explicit.to_string(),
                        None => unique_id(slugify(&name), &mut used_ids, &mut id_counters),
                    };
                    let lvl = level as u32;
                    if (2..=4).contains(&lvl) {
                        toc_entries.push((lvl, id.clone(), name));
                    }
                    // `permalink: ""` in markdown_render.py: an empty link the CSS draws.
                    let permalink = format!(
                        r##"<a class="headerlink" href="#{}" title="Permanent link"></a>"##,
                        html::escape(&id)
                    );
                    events.push(Event::Start(Tag::Heading {
                        level,
                        id: Some(id.into()),
                        classes,
                        attrs,
                    }));
                    events.extend(inner);
                    events.push(Event::InlineHtml(permalink.into()));
                    events.push(Event::End(TagEnd::Heading(level)));
                    heading = None;
                    image_depth = 0;
                }
                other => {
                    // Raw HTML tags, footnote references and image alt text are not
                    // part of the name (toc.py strips tags and removes footnote refs).
                    match &other {
                        Event::Text(t) | Event::Code(t) if image_depth == 0 => {
                            open.name.push_str(t)
                        }
                        Event::SoftBreak | Event::HardBreak => open.name.push(' '),
                        Event::Start(Tag::Image { .. }) => {
                            image_depth = image_depth.saturating_add(1)
                        }
                        Event::End(TagEnd::Image) => image_depth = image_depth.saturating_sub(1),
                        _ => {}
                    }
                    open.inner.push(other);
                }
            }
            continue;
        }
        match event {
            Event::Start(Tag::Heading {
                id, classes, attrs, ..
            }) => {
                heading = Some(OpenHeading {
                    id,
                    classes,
                    attrs,
                    ..OpenHeading::default()
                });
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

/// A heading being read: its start-tag attributes, inner events and plain text.
#[derive(Default)]
struct OpenHeading<'a> {
    id: Option<CowStr<'a>>,
    classes: Vec<CowStr<'a>>,
    attrs: Vec<(CowStr<'a>, Option<CowStr<'a>>)>,
    inner: Vec<Event<'a>>,
    name: String,
}

/// Python's `str.isspace` for the characters that matter here (it adds U+001C..U+001F).
fn is_py_space(c: char) -> bool {
    c.is_whitespace() || ('\x1c'..='\x1f').contains(&c)
}

/// toc.py's `strip_tags` ends with `' '.join(text.split())`.
fn collapse_whitespace(text: &str) -> String {
    text.split(is_py_space)
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// Python-Markdown's `toc.slugify(value, "-")` (unicode off): NFKD, drop non-ASCII, keep
/// `[\w\s-]`, strip, lower-case, then each run of `-` and whitespace becomes one `-`.
fn slugify(value: &str) -> String {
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
fn unique_id(id: String, ids: &mut HashSet<String>, counters: &mut HashMap<String, u64>) -> String {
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
        // Python: <h2 id="second">First… then <h2 id="second_1">Second…
        let (body, _toc) = render_markdown("## First {#second}\n\n## Second\n");
        assert_eq!(heading_ids(&body), ["second", "second_1"]);
    }

    fn heading_ids(body: &str) -> Vec<String> {
        Regex::new(r#"<h[1-6][^>]* id="([^"]*)""#)
            .map(|re| re.captures_iter(body).map(|c| c[1].to_string()).collect())
            .unwrap_or_default()
    }

    // Expected ids are py-md-view's render_markdown output (Python-Markdown 3.11.3).
    #[test]
    fn heading_ids_match_python_markdown() {
        let cases = [
            ("My Title", "my-title"),
            ("Hello, World!", "hello-world"),
            ("  Spaces   inside  ", "spaces-inside"),
            ("Café crème", "cafe-creme"),
            ("žlutý kůň", "zluty-kun"),
            ("日本語", "_1"),
            ("Emoji 🎉 party", "emoji-party"),
            ("A `code` span", "a-code-span"),
            ("*Emph* and **strong**", "emph-and-strong"),
            ("Tom &amp; Jerry", "tom-jerry"),
            ("Tom & Jerry", "tom-jerry"),
            ("a <b>bold</b> tag", "a-bold-tag"),
            ("x<br>y", "xy"),
            ("a<!-- c -->b", "ab"),
            ("Under_score", "under_score"),
            ("dash--dash", "dash-dash"),
            ("- lead", "-lead"),
            ("trail -", "trail-"),
            ("a - b", "a-b"),
            ("!!!", "_1"),
            ("Ⅻ ﬁ ①", "xii-fi-1"),
            ("foo_1", "foo_1"),
            ("Ünïcödé", "unicode"),
            ("Link [text](http://x)", "link-text"),
            ("Img ![alt](a.png) after", "img-after"),
            ("Note[^1]", "note"),
            ("1. Numbered", "1-numbered"),
            ("C++ & C#", "c-c"),
            ("über-cool", "uber-cool"),
            ("\u{a0}nbsp\u{a0}", "nbsp"),
            ("a\u{2028}b", "a-b"),
            (r"\*star\* x", "star-x"),
            ("\"><script>alert(1)</script>", "alert1"),
            ("a\" onmouseover=\"x", "a-onmouseoverx"),
            ("&lt;tag&gt;", "tag"),
            ("ÆØÅ æøå ß", "a-a"),
            ("ﬀ", "ff"),
        ];
        for (text, want) in cases {
            let (body, _) = render_markdown(&format!("## {text}\n\n[^1]: n\n"));
            assert_eq!(heading_ids(&body), [want], "heading {text:?}");
        }
    }

    #[test]
    fn duplicate_heading_ids_count_on_like_python_markdown() {
        let md = "## A\n\n## A\n\n## A_1\n\n## A\n\n## x {#a_3}\n\n## A\n\n## !\n\n## ?\n\n# Top\n\n##### Deep\n";
        let (body, toc) = render_markdown(md);
        let want = [
            "a", "a_1", "a_2", "a_4", "a_3", "a_5", "_1", "_2", "top", "deep",
        ];
        assert_eq!(heading_ids(&body), want);
        // The TOC (levels 2-4) links the same ids.
        assert!(toc.contains(r##"<a href="#a_4">A</a>"##) && !toc.contains("#top"));
    }

    #[test]
    fn many_equal_headings_get_distinct_ids() {
        let (body, _) = render_markdown(&"## Same\n\n".repeat(2000));
        let ids = heading_ids(&body);
        assert_eq!(ids.len(), 2000);
        assert_eq!(ids.iter().collect::<HashSet<_>>().len(), 2000);
        assert_eq!(ids[1999], "same_1999");
    }

    #[test]
    fn fragment_link_targets_the_heading_and_its_permalink() {
        let (body, _) = render_markdown("## My Title\n\n[go](#my-title)\n");
        assert!(body.contains(
            r##"<h2 id="my-title">My Title<a class="headerlink" href="#my-title" title="Permanent link"></a></h2>"##
        ));
        assert!(body.contains(r##"<a href="#my-title">go</a>"##));
    }

    #[test]
    fn hostile_heading_text_and_ids_cannot_add_attributes() {
        // Heading text never reaches an attribute, and an explicit id is escaped in the
        // permalink. (`{#a onclick=y}` is attr_list syntax, kept as Python-Markdown does.)
        let only_ours = Regex::new(
            r#"^<h2 id="[^"<>]*">.*<a class="headerlink" href="\#[^"<>]*" title="Permanent link"></a></h2>$"#,
        );
        for md in [
            "## a\" onmouseover=\"x\n",
            "## x {#a\"b}\n",
            "## x {#a'b\"c<d>}\n",
            "## <span title='\"'>t</span>\" x=\"\n",
        ] {
            let (body, _) = render_markdown(md);
            let line = body.trim_end();
            assert!(
                only_ours.as_ref().is_ok_and(|re| re.is_match(line)),
                "{line}"
            );
        }
    }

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
