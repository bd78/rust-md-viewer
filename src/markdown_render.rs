use crate::html;
use pulldown_cmark::{
    html as cmark_html, BrokenLink, CodeBlockKind, CowStr, Event, Options, Parser, RefDefs, Tag,
    TagEnd,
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
    LazyLock::new(|| Regex::new(r"<li>(\s*)\[([ xX])\]\s+").ok());

static SCRIPT_TAG: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"(?si)<script[^>]*>.*?</script>").ok());

/// admonition.py's `RE`, for one line.
static ADMONITION: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r#"^!!! ?([\w\-]+(?: +[\w\-]+)*)(?: +"(.*?)")? *$"#).ok());

/// abbr.py's `AbbrBlockprocessor.RE`, for one line (the title may be on the next line).
static ABBR_DEF: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"^\*\[([^\\]*?)\] ?: *(.*)$").ok());

/// Admonitions nested deeper than this stay text.
const MAX_ADMONITION_DEPTH: usize = 16;

fn options() -> Options {
    // T2.1: Disable smart punctuation and strikethrough to match Python-Markdown dialect exactly.
    // No ENABLE_TASKLISTS: py-md-view's `_task_lists` makes the checkboxes from the `[ ]` text.
    Options::ENABLE_TABLES
        .union(Options::ENABLE_FOOTNOTES)
        .union(Options::ENABLE_DEFINITION_LIST)
        .union(Options::ENABLE_HEADING_ATTRIBUTES)
}

pub fn render_markdown(text: &str) -> String {
    let options = options();

    // Admonitions and abbreviation definitions are rewritten in the source. Abbreviations
    // apply document-wide (also in admonition titles), so a first pass collects them.
    let (text, abbreviations) = if text.contains("!!!") || text.contains("*[") {
        let mut defs = Vec::new();
        let (collected, _) = preprocess(text, 0, None, &mut defs);
        let abbreviations = Abbreviations::new(&defs);
        // Titles are parsed alone; their reference links use the document's definitions,
        // as Python-Markdown's do. The block pass alone collects them: nothing is iterated.
        let refs = Parser::new_ext(&collected, options);
        let titles = (&abbreviations, refs.reference_definitions());
        let (text, _) = preprocess(text, 0, Some(titles), &mut Vec::new());
        (std::borrow::Cow::Owned(text), abbreviations)
    } else {
        (std::borrow::Cow::Borrowed(text), Abbreviations::default())
    };
    let text = text.as_ref();

    // First pass: collect explicit heading IDs so generated ones never collide.
    let reserved_ids: HashSet<String> = Parser::new_ext(text, options)
        .filter_map(|ev| match ev {
            Event::Start(Tag::Heading { id, .. }) => id.map(|s| s.to_string()),
            _ => None,
        })
        .collect();

    let parser = Parser::new_ext(text, options);

    let mut events = Vec::new();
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
    cmark_html::push_html(&mut body, abbreviations.apply(events).into_iter());

    post_process(&body)
}

/// Wraps mermaid source in the element mermaid.js looks for (markdown_render.py).
pub fn mermaid_block(source: &str) -> String {
    let escaped = html::escape(source.trim());
    format!(
        r#"<div class="mermaid-figure"><pre class="mermaid" data-src="{}">{}</pre></div>"#,
        escaped, escaped
    )
}

/// Rewrites Python-Markdown's `!!! type "Title"` admonitions (4-space body) into the HTML
/// admonition.py builds, with the body left as Markdown between raw `<div>` lines, and blanks
/// out `*[ABBR]: title` definitions, pushing them to `defs`. Lines in fenced code and in raw
/// HTML blocks are kept. `titles` (abbreviations and the document's link definitions) is
/// `None` in the pass that only collects definitions.
/// Returns the text and the fence (character, length) still open at its end.
///
/// shortcut: only blocks starting in column 0 (top level or inside another admonition) are
/// found, not those inside lists or block quotes; upgrade if documents need them there.
fn preprocess(
    text: &str,
    depth: usize,
    titles: Option<(&Abbreviations, &RefDefs)>,
    defs: &mut Vec<(String, String)>,
) -> (String, Option<(char, usize)>) {
    let lines: Vec<&str> = text.lines().collect();
    let mut out = String::with_capacity(text.len());
    let mut fence: Option<(char, usize)> = None;
    let mut html: Option<&[&str]> = None;
    let mut i = 0;
    while let Some(&line) = lines.get(i) {
        i += 1;
        if let Some((ch, len)) = fence {
            if closes_fence(line, ch, len) {
                fence = None;
            }
        } else if let Some(ends) = html {
            if ends_html_block(line, ends) {
                html = None;
            }
        } else if let Some(open) = opens_fence(line) {
            fence = Some(open);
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
    let known = |link: BrokenLink| {
        let def = refs.get(&link.reference)?;
        let title = def.title.as_deref().unwrap_or_default();
        Some((def.dest.to_string().into(), title.to_string().into()))
    };
    let events: Vec<Event> =
        Parser::new_with_broken_link_callback(title, options(), Some(known)).collect();
    match events.as_slice() {
        [Event::Start(Tag::Paragraph), inner @ .., Event::End(TagEnd::Paragraph)] => {
            let mut out = String::new();
            cmark_html::push_html(&mut out, abbreviations.apply(inner.to_vec()).into_iter());
            out
        }
        _ => html::escape(title),
    }
}

/// The removed indent of an admonition body line: 4 columns, a tab counting to the next stop.
fn dedent(line: &str) -> Option<&str> {
    let mut col = 0;
    for (i, c) in line.char_indices() {
        if col >= 4 {
            return line.get(i..);
        }
        match c {
            ' ' => col += 1,
            '\t' => col = (col / 4 + 1) * 4,
            _ => return None,
        }
    }
    (col >= 4).then_some("")
}

/// A CommonMark code fence opening: up to 3 spaces, then 3+ backticks or tildes.
fn opens_fence(line: &str) -> Option<(char, usize)> {
    let rest = line.strip_prefix("   ").or_else(|| line.strip_prefix("  "));
    let rest = rest.or_else(|| line.strip_prefix(' ')).unwrap_or(line);
    let ch = rest.chars().next().filter(|c| matches!(c, '`' | '~'))?;
    let len = rest.chars().take_while(|&c| c == ch).count();
    let info = rest.get(len..).unwrap_or("");
    (len >= 3 && !(ch == '`' && info.contains('`'))).then_some((ch, len))
}

fn closes_fence(line: &str, ch: char, len: usize) -> bool {
    let rest = line.trim_start_matches(' ');
    line.len() - rest.len() <= 3
        && rest.chars().take_while(|&c| c == ch).count() >= len
        // Only spaces and tabs may follow (CommonMark), not other Unicode spaces.
        && rest.trim_start_matches(ch).trim_matches([' ', '\t']).is_empty()
}

/// The end markers of the CommonMark raw HTML block (types 1 to 5) that `line` starts, if
/// any. Its lines are raw HTML, as Python-Markdown's stash keeps them: nothing is rewritten.
fn opens_html_block(line: &str) -> Option<&'static [&'static str]> {
    let rest = line.trim_start_matches(' ');
    if line.len() - rest.len() > 3 {
        return None;
    }
    let head: Vec<u8> = rest
        .bytes()
        .take(10)
        .map(|b| b.to_ascii_lowercase())
        .collect();
    let after_tag = |tag: &str| {
        let after = head.strip_prefix(b"<")?.strip_prefix(tag.as_bytes())?;
        matches!(after.first(), None | Some(b' ' | b'\t' | b'>')).then_some(())
    };
    if ["pre", "script", "style", "textarea"]
        .iter()
        .any(|t| after_tag(t).is_some())
    {
        Some(&["</pre>", "</script>", "</style>", "</textarea>"])
    } else if head.starts_with(b"<!--") {
        Some(&["-->"])
    } else if head.starts_with(b"<?") {
        Some(&["?>"])
    } else if rest.starts_with("<![CDATA[") {
        // Upper case only, unlike the tag names above (CommonMark).
        Some(&["]]>"])
    } else if head.get(..2) == Some(b"<!") && head.get(2).is_some_and(u8::is_ascii_alphabetic) {
        Some(&[">"])
    } else {
        None
    }
}

fn ends_html_block(line: &str, ends: &[&str]) -> bool {
    let line = line.to_ascii_lowercase();
    ends.iter().any(|end| line.contains(end))
}

/// abbr.py: defined abbreviations, wrapped in `<abbr title>` wherever they stand as whole
/// words in text (not in code, raw HTML or image alt text).
#[derive(Default)]
struct Abbreviations {
    titles: HashMap<String, String>,
    re: Option<Regex>,
}

impl Abbreviations {
    /// Later definitions win; a title of `""` or `''` removes the abbreviation.
    fn new(defs: &[(String, String)]) -> Self {
        let mut titles = HashMap::new();
        for (abbr, title) in defs {
            if title == "\"\"" || title == "''" {
                titles.remove(abbr);
            } else {
                titles.insert(abbr.clone(), title.clone());
            }
        }
        let mut keys: Vec<&String> = titles.keys().collect();
        keys.sort_by_key(|k| std::cmp::Reverse(k.len()));
        let pattern = keys
            .iter()
            .map(|k| regex::escape(k))
            .collect::<Vec<_>>()
            .join("|");
        // A pattern too big for the regex size limit fails to build: no abbreviations then.
        let re = (!keys.is_empty())
            .then(|| Regex::new(&format!(r"\b(?:{pattern})\b")).ok())
            .flatten();
        Self { titles, re }
    }

    fn apply<'a>(&self, events: Vec<Event<'a>>) -> Vec<Event<'a>> {
        let Some(re) = &self.re else { return events };
        let mut out = Vec::with_capacity(events.len());
        let mut image_depth = 0u32;
        // pulldown-cmark splits text runs; join them so a word is matched whole.
        let mut text: Option<String> = None;
        for event in events {
            if let Event::Text(t) = &event {
                if image_depth == 0 {
                    text.get_or_insert_with(String::new).push_str(t);
                    continue;
                }
            }
            if let Some(t) = text.take() {
                self.wrap(&t, re, &mut out);
            }
            match &event {
                Event::Start(Tag::Image { .. }) => image_depth = image_depth.saturating_add(1),
                Event::End(TagEnd::Image) => image_depth = image_depth.saturating_sub(1),
                _ => {}
            }
            out.push(event);
        }
        if let Some(t) = text {
            self.wrap(&t, re, &mut out);
        }
        out
    }

    fn wrap(&self, text: &str, re: &Regex, out: &mut Vec<Event<'_>>) {
        let mut last = 0;
        for m in re.find_iter(text) {
            let Some(title) = self.titles.get(m.as_str()) else {
                continue;
            };
            out.push(Event::Text(
                text.get(last..m.start()).unwrap_or("").to_string().into(),
            ));
            // ElementTree leaves `'` as is in attributes.
            let title = html::escape(title).replace("&#x27;", "'");
            out.push(Event::InlineHtml(
                format!("<abbr title=\"{title}\">").into(),
            ));
            out.push(Event::Text(m.as_str().to_string().into()));
            out.push(Event::InlineHtml("</abbr>".into()));
            last = m.end();
        }
        out.push(Event::Text(
            text.get(last..).unwrap_or("").to_string().into(),
        ));
    }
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
                let checked = if caps.get(2).is_some_and(|m| m.as_str() == " ") {
                    ""
                } else {
                    " checked"
                };
                // The whitespace before `[ ]` is dropped, as in py-md-view.
                format!("<li class=\"task-item\"><input type=\"checkbox\" disabled{checked}> ")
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
        let body = render_markdown("## First {#second}\n\n## Second\n");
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
            let body = render_markdown(&format!("## {text}\n\n[^1]: n\n"));
            assert_eq!(heading_ids(&body), [want], "heading {text:?}");
        }
    }

    #[test]
    fn duplicate_heading_ids_count_on_like_python_markdown() {
        let md = "## A\n\n## A\n\n## A_1\n\n## A\n\n## x {#a_3}\n\n## A\n\n## !\n\n## ?\n\n# Top\n\n##### Deep\n";
        let body = render_markdown(md);
        let want = [
            "a", "a_1", "a_2", "a_4", "a_3", "a_5", "_1", "_2", "top", "deep",
        ];
        assert_eq!(heading_ids(&body), want);
    }

    #[test]
    fn many_equal_headings_get_distinct_ids() {
        let body = render_markdown(&"## Same\n\n".repeat(2000));
        let ids = heading_ids(&body);
        assert_eq!(ids.len(), 2000);
        assert_eq!(ids.iter().collect::<HashSet<_>>().len(), 2000);
        assert_eq!(ids[1999], "same_1999");
    }

    #[test]
    fn fragment_link_targets_the_heading_and_its_permalink() {
        let body = render_markdown("## My Title\n\n[go](#my-title)\n");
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
            let body = render_markdown(md);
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
        let body = render_markdown(md);
        assert!(
            body.contains("id=\"my-title\""),
            "explicit ID on h1 (outside TOC levels 2-4) must be preserved"
        );
    }

    #[test]
    fn test_markdown_tables_and_footnotes() {
        let md = "| Header | Title |\n| --- | --- |\n| Cell 1 | Cell 2 |\n\nHere is a footnote[^1].\n\n[^1]: Footnote text.";
        let body = render_markdown(md);
        assert!(body.contains("<table>") || body.contains("<thead>"));
        assert!(body.contains("Cell 1"));
        assert!(body.contains("Footnote text") || body.contains("footnote"));
    }

    #[test]
    fn test_task_lists() {
        let input = "<li> [ ] task</li><li> [x] done</li>";
        let expected = "<li class=\"task-item\"><input type=\"checkbox\" disabled> task</li><li class=\"task-item\"><input type=\"checkbox\" disabled checked> done</li>";
        assert_eq!(_task_lists(input), expected);
    }

    // Expected HTML in the tests below is py-md-view's render_markdown output
    // (Python-Markdown 3.11.3), unless a comment says otherwise.
    fn assert_renders(md: &str, want: &str) {
        let body = render_markdown(md);
        assert_eq!(body.trim_end(), want, "markdown {md:?}");
    }

    #[test]
    fn task_lists_match_python() {
        assert_renders(
            "- [ ] todo\n- [x] done\n- [X] Done\n- [ ]nospace\n- [] no\n",
            "<ul>\n<li class=\"task-item\"><input type=\"checkbox\" disabled> todo</li>\n\
             <li class=\"task-item\"><input type=\"checkbox\" disabled checked> done</li>\n\
             <li class=\"task-item\"><input type=\"checkbox\" disabled checked> Done</li>\n\
             <li>[ ]nospace</li>\n<li>[] no</li>\n</ul>",
        );
        assert_renders(
            "1. [ ] ordered\n2. [x] o2\n",
            "<ol>\n<li class=\"task-item\"><input type=\"checkbox\" disabled> ordered</li>\n\
             <li class=\"task-item\"><input type=\"checkbox\" disabled checked> o2</li>\n</ol>",
        );
        assert_renders(
            "- [ ]   lots of space\n- [ ]\ttab\n",
            "<ul>\n<li class=\"task-item\"><input type=\"checkbox\" disabled> lots of space</li>\n\
             <li class=\"task-item\"><input type=\"checkbox\" disabled> tab</li>\n</ul>",
        );
        // The Python quirk: items of a loose list keep the literal `[ ]`.
        assert_renders(
            "- [ ] loose\n\n- [x] loose2\n",
            "<ul>\n<li>\n<p>[ ] loose</p>\n</li>\n<li>\n<p>[x] loose2</p>\n</li>\n</ul>",
        );
        // Raw `<LI>` is not a task item (the Python regex is case-sensitive).
        assert_renders("<LI>[ ] raw", "<LI>[ ] raw");
    }

    #[test]
    fn admonitions_match_python() {
        let cases = [
            (
                "!!! note\n    Body text.\n",
                "<div class=\"admonition note\">\n<p class=\"admonition-title\">Note</p>\n<p>Body text.</p>\n</div>",
            ),
            (
                "!!! warning \"Be careful\"\n    Body.\n\n    Second para.\n",
                "<div class=\"admonition warning\">\n<p class=\"admonition-title\">Be careful</p>\n<p>Body.</p>\n<p>Second para.</p>\n</div>",
            ),
            (
                "!!! note \"\"\n    No title.\n",
                "<div class=\"admonition note\">\n<p>No title.</p>\n</div>",
            ),
            (
                "!!! danger custom \"Two classes\"\n    x\n",
                "<div class=\"admonition danger custom\">\n<p class=\"admonition-title\">Two classes</p>\n<p>x</p>\n</div>",
            ),
            (
                "!!! note \"a *b* `c`\"\n    x\n",
                "<div class=\"admonition note\">\n<p class=\"admonition-title\">a <em>b</em> <code>c</code></p>\n<p>x</p>\n</div>",
            ),
            (
                "!!! note\n    outer\n\n    !!! tip\n        inner\n",
                "<div class=\"admonition note\">\n<p class=\"admonition-title\">Note</p>\n<p>outer</p>\n\
                 <div class=\"admonition tip\">\n<p class=\"admonition-title\">Tip</p>\n<p>inner</p>\n</div>\n</div>",
            ),
            (
                "text\n!!! note\n    body\n",
                "<p>text</p>\n<div class=\"admonition note\">\n<p class=\"admonition-title\">Note</p>\n<p>body</p>\n</div>",
            ),
            (
                "!!! note\nnot indented\n",
                "<div class=\"admonition note\">\n<p class=\"admonition-title\">Note</p>\n</div>\n<p>not indented</p>",
            ),
            (
                "!!! Note\n    x\n",
                "<div class=\"admonition note\">\n<p class=\"admonition-title\">Note</p>\n<p>x</p>\n</div>",
            ),
            (
                "!!!note\n    x\n",
                "<div class=\"admonition note\">\n<p class=\"admonition-title\">Note</p>\n<p>x</p>\n</div>",
            ),
            (
                "!!! note-x \"T\"\n    x\n",
                "<div class=\"admonition note-x\">\n<p class=\"admonition-title\">T</p>\n<p>x</p>\n</div>",
            ),
            (
                "!!! note\n",
                "<div class=\"admonition note\">\n<p class=\"admonition-title\">Note</p>\n</div>",
            ),
            // Not admonitions. (Python keeps the 4-space indent of `x` in the paragraph.)
            ("??? note\n    x\n", "<p>??? note\nx</p>"),
            ("!!! note \"unterminated\n    x\n", "<p>!!! note \"unterminated\nx</p>"),
            ("!!! note \"T\" extra\n    x\n", "<p>!!! note \"T\" extra\nx</p>"),
        ];
        for (md, want) in cases {
            assert_renders(md, want);
        }
    }

    #[test]
    fn admonition_markers_in_fenced_code_stay_code() {
        assert_renders(
            "```\n!!! note\n    x\n*[A]: y\n```\n\nA\n",
            "<div class=\"codehilite\"><pre><span></span><code>!!! note\n    x\n*[A]: y\n</code></pre></div>\n<p>A</p>",
        );
        // Rust only: Python-Markdown reads no indented fences, pulldown-cmark does; a fence
        // left open in an admonition body is closed with the admonition.
        assert_renders(
            "!!! note\n    ```\n    code\nafter\n",
            "<div class=\"admonition note\">\n<p class=\"admonition-title\">Note</p>\n\
             <div class=\"codehilite\"><pre><span></span><code>code\n</code></pre></div></div>\n<p>after</p>",
        );
    }

    #[test]
    fn markers_in_raw_html_blocks_and_unclosed_fences_stay_as_written() {
        // Inside a raw HTML block (Python-Markdown stashes it whole) nothing is rewritten.
        for md in [
            "<pre>\n!!! note\n    x\n*[A]: y\n</pre>\n\nA\n",
            "<!--\n!!! note\n    x\n*[A]: y\n-->\n\nA\n",
            "<SCRIPT type=\"x\">\n!!! note\n</script>\n\nA\n",
        ] {
            let body = render_markdown(md);
            assert!(!body.contains("admonition"), "{md:?}: {body}");
            assert!(body.trim_end().ends_with("\n<p>A</p>"), "{md:?}: {body}");
        }
        // CDATA opens a block in upper case only; tag names in any case.
        let cdata = |opener: &str| {
            render_markdown(&format!("{opener}\n!!! note\n    x\n")).contains("admonition-title")
        };
        assert!(!cdata("<![CDATA["));
        assert!(cdata("<![cdata["));
        assert!(!cdata("<PrE>"));
        // After the block ends, markers work again; a one-line block opens nothing.
        let body = render_markdown("<!-- c -->\n<pre>x</pre>\n\n!!! note\n    x\n");
        assert!(body.contains("<div class=\"admonition note\">"), "{body}");
        // A non-breaking space after the delimiters does not close a fence (CommonMark).
        let body = render_markdown("```\ncode\n```\u{a0}\n!!! note\n    x\n");
        assert!(!body.contains("admonition"), "{body}");
        // An abbreviation with no title does not take the fence after it as its title.
        assert_renders(
            "*[A]:\n```\nA\n```\n",
            "<p>*[A]:</p>\n<div class=\"codehilite\"><pre><span></span><code>A\n</code></pre></div>",
        );
    }

    #[test]
    fn reference_links_in_admonition_titles_use_the_documents_definitions() {
        assert_renders(
            "!!! note \"See [x] and [y][]\"\n    [y]: /b \"T\"\n\n[x]: /a\n",
            "<div class=\"admonition note\">\n<p class=\"admonition-title\">See <a href=\"/a\">x</a> and <a href=\"/b\" title=\"T\">y</a></p>\n</div>",
        );
    }

    #[test]
    fn hostile_admonition_titles_and_classes_stay_inert() {
        // Python passes this title's raw HTML through (CSP then blocks the script); a title
        // pulldown-cmark reads as an HTML block is escaped here instead.
        assert_renders(
            "!!! tip \"<script>alert(1)</script> & \\\"q\\\"\"\n    x\n",
            "<div class=\"admonition tip\">\n<p class=\"admonition-title\">&lt;script&gt;alert(1)&lt;/script&gt; &amp; \\&quot;q\\&quot;</p>\n<p>x</p>\n</div>",
        );
        // Inline raw HTML is kept, as in Python, and script tags are stripped as everywhere.
        assert_renders(
            "!!! tip \"a <script>x</script> b\"\n    x\n",
            "<div class=\"admonition tip\">\n<p class=\"admonition-title\">a  b</p>\n<p>x</p>\n</div>",
        );
        // Quotes and angle brackets cannot reach the class attribute.
        assert_renders("!!! a\"b\n    x\n", "<p>!!! a\"b\nx</p>");
        // Deep nesting is bounded and does not overflow the stack.
        let deep: String = (0..200)
            .map(|d| format!("{}!!! note\n", "    ".repeat(d)))
            .collect();
        let body = render_markdown(&deep);
        assert_eq!(
            body.matches("<div class=\"admonition note\">").count(),
            MAX_ADMONITION_DEPTH
        );
    }

    #[test]
    fn abbreviations_match_python() {
        let cases = [
            (
                "The HTML spec is maintained by W3C. HTML5 HTMLx xHTML.\n\n*[HTML]: Hyper Text Markup Language\n*[W3C]:  World Wide Web Consortium\n",
                "<p>The <abbr title=\"Hyper Text Markup Language\">HTML</abbr> spec is maintained by <abbr title=\"World Wide Web Consortium\">W3C</abbr>. HTML5 HTMLx xHTML.</p>",
            ),
            (
                "A \"q\" <b>.\n\n*[q]: say \"hi\" <x> & y's\n",
                "<p>A \"<abbr title=\"say &quot;hi&quot; &lt;x&gt; &amp; y's\">q</abbr>\" <b>.</p>",
            ),
            ("Use C++ now.\n\n*[C++]: plus\n", "<p>Use C++ now.</p>"),
            (
                "`HTML` and HTML and [HTML](x) and **HTML**\n\n*[HTML]: H\n",
                "<p><code>HTML</code> and <abbr title=\"H\">HTML</abbr> and <a href=\"x\"><abbr title=\"H\">HTML</abbr></a> and <strong><abbr title=\"H\">HTML</abbr></strong></p>",
            ),
            (
                "# HTML\n\nHTML\n\n*[HTML]: H\n",
                "<h1 id=\"html\"><abbr title=\"H\">HTML</abbr><a class=\"headerlink\" href=\"#html\" title=\"Permanent link\"></a></h1>\n<p><abbr title=\"H\">HTML</abbr></p>",
            ),
            ("*[A]: one\n*[A]: two\n\nA\n", "<p><abbr title=\"two\">A</abbr></p>"),
            ("*[A]: one\n*[A]: \"\"\n\nA\n", "<p>A</p>"),
            ("*[a b]: two words\n\na b\n", "<p><abbr title=\"two words\">a b</abbr></p>"),
            ("*[A]:\n  on the next line\n\nA\n", "<p><abbr title=\"on the next line\">A</abbr></p>"),
            (
                "!!! note \"HTML\"\n    HTML\n\n*[HTML]: H\n",
                "<div class=\"admonition note\">\n<p class=\"admonition-title\"><abbr title=\"H\">HTML</abbr></p>\n<p><abbr title=\"H\">HTML</abbr></p>\n</div>",
            ),
            // Image alt text is an attribute: never wrapped (Python orders alt first).
            ("![HTML](a.png)\n\n*[HTML]: H\n", "<p><img src=\"a.png\" alt=\"HTML\" /></p>"),
        ];
        for (md, want) in cases {
            assert_renders(md, want);
        }
    }

    #[test]
    fn test_render_markdown_basic() {
        let body = render_markdown("# Hello\n\nworld");
        assert!(body.contains("<h1") && body.contains("Hello"));
        assert!(body.contains("<p>world</p>") || body.contains("<p>\nworld\n</p>"));
    }

    #[test]
    fn test_code_highlighting_behavior() {
        // Unlabeled block stays plain with codehilite wrapper
        let body1 = render_markdown("```\nlet x = 1;\n```");
        assert!(body1.contains(r#"<div class="codehilite"><pre><span></span><code>let x = 1;"#));

        // Labeled block uses classed highlighting
        let body2 = render_markdown("```rust\nlet x = 1;\n```");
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
        let body = render_markdown(md);
        assert!(body.contains(r#"<p align="center">Centered</p>"#));
        assert!(body.contains("<details>"));
        assert!(body.contains("<summary>Details</summary>"));
        assert!(body.contains("<kbd>Ctrl</kbd>"));
        assert!(body.contains(r#"width="100""#));
    }
}
