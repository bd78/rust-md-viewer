mod attr_list;
mod footnotes;
mod lists;
mod md_in_html;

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

/// An opening `<script` left without its end tag would swallow the page's own configuration script.
static SCRIPT_OPEN: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new(r"(?i)<script").ok());

/// admonition.py's `RE`, for one line.
static ADMONITION: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r#"^!!! ?([\w\-]+(?: +[\w\-]+)*)(?: +"(.*?)")? *$"#).ok());

/// markdown_render.py's `MERMAID_FENCE`, on the info string: `mermaid`, `{.mermaid}`, `{ mermaid }`…
static MERMAID_INFO: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"(?i)^(?:\{ *\.?)?mermaid\b").ok());

/// abbr.py's `AbbrBlockprocessor.RE`, for one line (the title may be on the next line).
static ABBR_DEF: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"^\*\[([^\\]*?)\] ?: *(.*)$").ok());

/// A list item's marker and the space after it. Python-Markdown has no `1)` marker.
static LIST_ITEM: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"^ {0,3}(?:[-*+]|[0-9]{1,9}\.)(?:[ \t]+|$)").ok());

/// Admonitions, block quotes and list items nested deeper than this stay text.
const MAX_ADMONITION_DEPTH: usize = 16;

fn options() -> Options {
    // T2.1: Disable smart punctuation and strikethrough to match Python-Markdown dialect exactly.
    // No ENABLE_TASKLISTS: py-md-view's `_task_lists` makes the checkboxes from the `[ ]` text.
    Options::ENABLE_TABLES
        .union(Options::ENABLE_FOOTNOTES)
        .union(Options::ENABLE_DEFINITION_LIST)
    // Heading attributes are attr_list's, with the rest of the document (attr_list.rs).
}

pub fn render_markdown(text: &str) -> String {
    let options = options();
    let mut span_headings = Vec::new();
    let text = md_in_html::apply(text, &mut span_headings);
    let text = hash_headings(text.as_ref());
    let text = text.as_ref();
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
    let text = lists::python_indents(text);
    let text = setext_paragraphs(text.as_ref());
    let text = text.as_ref();

    let mut parsed =
        lists::python_looseness(text, Parser::new_ext(text, options).into_offset_iter());
    let before = parsed.clone();
    // Explicit ids, which generated heading ids never take.
    let mut used_ids = attr_list::apply(&mut parsed);
    used_ids.extend(span_headings.iter().filter_map(|h| h.id.clone()));
    let mut span_headings = span_headings.into_iter();
    // The id of the span-mode heading whose permalink is still to be written.
    let mut permalink_id: Option<String> = None;
    let mut names = heading_names(&parsed, &before).into_iter();

    let mut events = Vec::new();
    let mut id_counters = HashMap::new();
    let mut heading: Option<OpenHeading> = None;

    let mut iter = parsed.into_iter();
    while let Some(event) = iter.next() {
        // A span-mode heading from md_in_html: the id and permalink go at its markers.
        if let Event::Html(raw) = &event {
            if raw.contains(md_in_html::HEADING) || raw.contains(md_in_html::PERMALINK) {
                let mut raw = raw.to_string();
                if raw.contains(md_in_html::HEADING) {
                    let (attr, id) = match span_headings.next() {
                        Some(md_in_html::SpanHeading { id: Some(id), .. }) => (String::new(), id),
                        Some(md_in_html::SpanHeading { name, id: None }) => {
                            let slug = slugify(&collapse_whitespace(&name));
                            let id = unique_id(slug, &mut used_ids, &mut id_counters);
                            (format!(" id=\"{}\"", html::escape(&id)), id)
                        }
                        None => (String::new(), String::new()),
                    };
                    let at = format!(">{}", md_in_html::HEADING);
                    raw = raw.replacen(&at, &format!("{attr}>"), 1);
                    raw = raw.replace(md_in_html::HEADING, "");
                    permalink_id = Some(id);
                }
                if raw.contains(md_in_html::PERMALINK) {
                    // An explicit id is written as in the document, entities included.
                    let link = permalink_id.take().map_or(String::new(), |id| {
                        let href = id
                            .replace('"', "&quot;")
                            .replace('<', "&lt;")
                            .replace('>', "&gt;");
                        format!(
                            r##"<a class="headerlink" href="#{href}" title="Permanent link"></a>"##
                        )
                    });
                    raw = raw.replacen(md_in_html::PERMALINK, &link, 1);
                    raw = raw.replace(md_in_html::PERMALINK, "");
                }
                events.push(Event::Html(raw.into()));
                continue;
            }
        }
        if let Some(open) = heading.as_mut() {
            match event {
                Event::End(TagEnd::Heading(level)) => {
                    let OpenHeading {
                        id,
                        classes,
                        attrs,
                        inner,
                    } = std::mem::take(open);
                    let name = collapse_whitespace(&names.next().unwrap_or_default());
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
                    let tag = level.to_string();
                    let mut attrs = attr_list::heading_attrs(&id, classes, attrs);
                    // toc.py reads it for its table of contents (unused here) and removes it.
                    attrs.remove("data-toc-label");
                    events.push(Event::Html(attr_list::start_tag(&tag, &attrs, ">").into()));
                    events.extend(inner);
                    events.push(Event::InlineHtml(permalink.into()));
                    events.push(Event::End(TagEnd::Heading(level)));
                    heading = None;
                }
                other => open.inner.push(other),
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
                let info = match kind {
                    CodeBlockKind::Fenced(info) => info.as_ref(),
                    CodeBlockKind::Indented => "",
                };
                let lang_str = info.split_whitespace().next().unwrap_or("");
                let mermaid = MERMAID_INFO.as_ref().is_some_and(|re| re.is_match(info));
                let mut code = String::new();
                for next_event in iter.by_ref() {
                    match next_event {
                        Event::Text(t) => code.push_str(&t),
                        Event::End(TagEnd::CodeBlock) => break,
                        _ => {}
                    }
                }
                if mermaid {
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
    let events = footnotes::apply(md_in_html::merge_lists(events));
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
/// Block quotes and the blocks of a list item that follow a blank line (4-space indent, as
/// Python-Markdown's ListIndentProcessor) are processed too, without their prefix, and so
/// is an item that starts with an admonition (`- !!! note`).
fn preprocess(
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
fn hash_headings(text: &str) -> std::borrow::Cow<'_, str> {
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
fn setext_paragraphs(text: &str) -> std::borrow::Cow<'_, str> {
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

/// The events of `text` read as one paragraph of inline Markdown, without the paragraph tags.
fn inline_events<'a>(text: &'a str, refs: &RefDefs) -> Option<Vec<Event<'a>>> {
    let known = |link: BrokenLink| {
        let def = refs.get(&link.reference)?;
        let title = def.title.as_deref().unwrap_or_default();
        Some((def.dest.to_string().into(), title.to_string().into()))
    };
    let events: Vec<Event> =
        Parser::new_with_broken_link_callback(text, options(), Some(known)).collect();
    match events.as_slice() {
        // A paragraph ending inside means the text holds several blocks.
        [Event::Start(Tag::Paragraph), inner @ .., Event::End(TagEnd::Paragraph)]
            if !inner.contains(&Event::End(TagEnd::Paragraph)) =>
        {
            Some(inner.to_vec())
        }
        _ => None,
    }
}

/// toc.py's name for a heading whose content is the inline Markdown `text`.
fn inline_name(text: &str, refs: &RefDefs) -> String {
    let Some(inner) = inline_events(text, refs) else {
        return String::new();
    };
    let level = pulldown_cmark::HeadingLevel::H1;
    let start = Tag::Heading {
        level,
        id: None,
        classes: Vec::new(),
        attrs: Vec::new(),
    };
    let events: Vec<Event> = std::iter::once(Event::Start(start))
        .chain(inner)
        .chain(std::iter::once(Event::End(TagEnd::Heading(level))))
        .collect();
    heading_names(&events, &events).concat()
}

/// Where a list item's content starts, given its `LIST_ITEM` match. CommonMark: 1 to 4
/// spaces after the marker, else the content starts one space after it.
fn content_column(item: &str) -> usize {
    let marker = item.trim_end().len();
    let gap = item.len() - marker;
    if (1..=4).contains(&gap) && !item.contains('\t') {
        item.len()
    } else {
        marker + 1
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

/// A block quote line without its `>` and the one space after it.
fn quote_content(line: &str) -> Option<&str> {
    let rest = line.trim_start_matches(' ');
    let rest = rest
        .strip_prefix('>')
        .filter(|_| line.len() - rest.len() <= 3)?;
    Some(rest.strip_prefix(' ').unwrap_or(rest))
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

/// The plain text of each heading, in order, as toc.py reads it: text and code, not tags,
/// footnote references or image alt text. `events` are after attr_list, which removes the
/// attribute lists and turns a code span with attributes into HTML; `before` is the same
/// stream before it ran, which still has that code text.
fn heading_names(events: &[Event], before: &[Event]) -> Vec<String> {
    let mut names = Vec::new();
    let mut current: Option<String> = None;
    let mut image_depth = 0u32;
    for (event, original) in events.iter().zip(before) {
        match event {
            Event::Start(Tag::Heading { .. }) => {
                current = Some(String::new());
                image_depth = 0;
            }
            Event::End(TagEnd::Heading(_)) => names.extend(current.take()),
            _ => {
                let Some(name) = current.as_mut() else {
                    continue;
                };
                match (event, original) {
                    (Event::Text(t), _) if image_depth == 0 => name.push_str(t),
                    (Event::Code(t), _) | (Event::InlineHtml(_), Event::Code(t))
                        if image_depth == 0 =>
                    {
                        name.push_str(t);
                    }
                    (Event::SoftBreak | Event::HardBreak, _) => name.push(' '),
                    (Event::Start(Tag::Image { .. }), _) => {
                        image_depth = image_depth.saturating_add(1);
                    }
                    (Event::End(TagEnd::Image), _) => {
                        image_depth = image_depth.saturating_sub(1);
                    }
                    _ => {}
                }
            }
        }
    }
    names
}

/// A heading being read: its start-tag attributes and inner events.
#[derive(Default)]
struct OpenHeading<'a> {
    id: Option<CowStr<'a>>,
    classes: Vec<CowStr<'a>>,
    attrs: Vec<(CowStr<'a>, Option<CowStr<'a>>)>,
    inner: Vec<Event<'a>>,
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
    let html = SCRIPT_OPEN
        .as_ref()
        .map(|re| re.replace_all(&html, "&lt;script").into_owned())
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

    /// As `assert_renders`, ignoring whitespace between tags (as tests/golden.rs does).
    fn assert_renders_like(md: &str, want: &str) {
        let squeeze = |s: &str| {
            Regex::new(r">\s+<")
                .map(|re| re.replace_all(s.trim(), "><").into_owned())
                .unwrap_or_default()
        };
        assert_eq!(
            squeeze(&render_markdown(md)),
            squeeze(want),
            "markdown {md:?}"
        );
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
    fn list_items_are_loose_or_tight_one_by_one_like_python() {
        // py-md-view output for each: an item's text is in a `<p>` only next to a blank line.
        let cases = [
            ("- a\n- b\n\n- c\n", "<ul><li>a</li><li><p>b</p></li><li><p>c</p></li></ul>"),
            ("- a\n\n- b\n- c\n", "<ul><li><p>a</p></li><li><p>b</p></li><li>c</li></ul>"),
            ("- a\n\n- b\n* c\n", "<ul><li><p>a</p></li><li><p>b</p></li><li>c</li></ul>"),
            ("- a\n- b\n- c\n\n- d\n- e\n", "<ul><li>a</li><li>b</li><li><p>c</p></li><li><p>d</p></li><li>e</li></ul>"),
            ("- a\n- b\n- c\n\n- d\n", "<ul><li>a</li><li>b</li><li><p>c</p></li><li><p>d</p></li></ul>"),
            ("- a\n- b\n\n- c\n\nafter\n", "<ul><li>a</li><li><p>b</p></li><li><p>c</p></li></ul><p>after</p>"),
            ("1. a\n2. b\n\n3. c\n4. d\n", "<ol><li>a</li><li><p>b</p></li><li><p>c</p></li><li>d</li></ol>"),
            ("> - a\n> - b\n>\n> - c\n", "<blockquote><ul><li>a</li><li><p>b</p></li><li><p>c</p></li></ul></blockquote>"),
            ("- a\n    - b\n    - c\n\n- d\n", "<ul><li><p>a</p><ul><li>b</li><li>c</li></ul></li><li><p>d</p></li></ul>"),
            // A blank line inside a nested list wraps the item holding it, which CommonMark keeps tight.
            ("- a\n    - b\n\n    - c\n", "<ul><li><p>a</p><ul><li><p>b</p></li><li><p>c</p></li></ul></li></ul>"),
            ("- x\n    - a\n    - b\n\n    - c\n    - d\n", "<ul><li><p>x</p><ul><li>a</li><li><p>b</p></li><li><p>c</p></li><li>d</li></ul></li></ul>"),
            ("- a\n- b\n\n- c\n    - d\n    - e\n", "<ul><li>a</li><li><p>b</p></li><li><p>c</p><ul><li>d</li><li>e</li></ul></li></ul>"),
            // A tight item of a loose list gets its checkbox.
            ("- [ ] a\n- [x] b\n\n- [ ] c\n", "<ul><li class=\"task-item\"><input type=\"checkbox\" disabled> a</li><li><p>[x] b</p></li><li><p>[ ] c</p></li></ul>"),
            ("- a\n\n    !!! note\n        - x\n        - y\n\n        - z\n", "<ul><li><p>a</p><div class=\"admonition note\"><p class=\"admonition-title\">Note</p><ul><li>x</li><li><p>y</p></li><li><p>z</p></li></ul></div></li></ul>"),
            ("<div markdown=\"1\">\n- a\n- b\n\n- c\n- d\n</div>\n", "<div><ul><li>a</li><li><p>b</p></li><li><p>c</p></li><li>d</li></ul></div>"),
        ];
        for (md, want) in cases {
            assert_renders_like(md, want);
        }
    }

    #[test]
    fn mermaid_wrapper_forms_match_python() {
        let fig = |s: &str| {
            format!(
                r#"<div class="mermaid-figure"><pre class="mermaid" data-src="{s}">{s}</pre></div>"#
            )
        };
        for md in [
            "~~~ { .mermaid }\nA--B\n~~~\n",
            "```{.mermaid}\nA--B\n```\n",
            "``` {mermaid}\nA--B\n```\n",
            "```Mermaid\nA--B\n```\n",
            "```mermaid-x\nA--B\n```\n",
        ] {
            assert_renders(md, &fig("A--B"));
        }
        // `\b`: a longer word is another language.
        assert!(!render_markdown("```mermaidx\nA\n```\n").contains("mermaid-figure"));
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
    fn an_admonition_on_a_list_items_first_line_matches_python() {
        let cases = [
            (
                "- a\n\n- !!! tip \"T\"\n    body\n\n    after\n",
                "<ul>\n<li>\n<p>a</p>\n</li>\n<li>\n<div class=\"admonition tip\">\n<p class=\"admonition-title\">T</p>\n<p>body</p>\n</div>\n<p>after</p>\n</li>\n</ul>",
            ),
            // After a blank line, the admonition goes on at 8 spaces, as Python's does.
            (
                "* !!! note\n        b\n\n        c\n",
                "<ul>\n<li>\n<div class=\"admonition note\">\n<p class=\"admonition-title\">Note</p>\n<div class=\"codehilite\"><pre><span></span><code>b\n</code></pre></div>\n<p>c</p>\n</div>\n</li>\n</ul>",
            ),
            (
                "- !!! note\n\n    body\n",
                "<ul>\n<li>\n<div class=\"admonition note\">\n<p class=\"admonition-title\">Note</p>\n</div>\n<p>body</p>\n</li>\n</ul>",
            ),
        ];
        for (md, want) in cases {
            assert_renders_like(md, want);
        }
        assert!(!render_markdown("- text !!! note\n    b\n").contains("admonition"));
        // A wide gap or a tab after the marker is still the item's content, not code.
        for md in ["-      !!! note\n    x\n", "1.\t!!! note\n    x\n"] {
            let body = render_markdown(md);
            assert!(
                body.contains("<div class=\"admonition note\">"),
                "{md:?}: {body}"
            );
            assert!(!body.contains("<code>"), "{md:?}: {body}");
        }
        // Items nested in first-line admonitions are bounded.
        let deep: String = (0..200)
            .map(|k| format!("{}- !!! note\n", "    ".repeat(k)))
            .collect();
        assert!(render_markdown(&deep).matches("admonition note").count() <= MAX_ADMONITION_DEPTH);
    }

    #[test]
    fn admonitions_and_abbreviations_in_lists_and_quotes_match_python() {
        let cases = [
            (
                "- item\n\n    !!! note \"In a list\"\n        body\n",
                "<ul>\n<li>\n<p>item</p>\n<div class=\"admonition note\">\n<p class=\"admonition-title\">In a list</p>\n<p>body</p>\n</div>\n</li>\n</ul>",
            ),
            (
                "> !!! warning\n>     in a quote\n>\n> after\n",
                "<blockquote>\n<div class=\"admonition warning\">\n<p class=\"admonition-title\">Warning</p>\n<p>in a quote</p>\n</div>\n<p>after</p>\n</blockquote>",
            ),
            (
                "> *[QQ]: quoted\n>\n> QQ text\n",
                "<blockquote>\n<p><abbr title=\"quoted\">QQ</abbr> text</p>\n</blockquote>",
            ),
            (
                "1. num\n\n    *[NUM]: Number\n\n    NUM here\n",
                "<ol>\n<li>\n<p>num</p>\n<p><abbr title=\"Number\">NUM</abbr> here</p>\n</li>\n</ol>",
            ),
            (
                "- outer\n\n    - inner\n\n        !!! note\n            deep\n",
                "<ul>\n<li>\n<p>outer</p>\n<ul>\n<li>\n<p>inner</p>\n<div class=\"admonition note\">\n<p class=\"admonition-title\">Note</p>\n<p>deep</p>\n</div>\n</li>\n</ul>\n</li>\n</ul>",
            ),
            (
                "> > !!! danger\n> >     two\n",
                "<blockquote>\n<blockquote>\n<div class=\"admonition danger\">\n<p class=\"admonition-title\">Danger</p>\n<p>two</p>\n</div>\n</blockquote>\n</blockquote>",
            ),
            (
                "- a\n\n    > !!! tip \"Q\"\n    >     q\n",
                "<ul>\n<li>\n<p>a</p>\n<blockquote>\n<div class=\"admonition tip\">\n<p class=\"admonition-title\">Q</p>\n<p>q</p>\n</div>\n</blockquote>\n</li>\n</ul>",
            ),
            (
                "> plain quote\n> HTML\n\n*[HTML]: H\n",
                "<blockquote>\n<p>plain quote\n<abbr title=\"H\">HTML</abbr></p>\n</blockquote>",
            ),
        ];
        for (md, want) in cases {
            assert_renders_like(md, want);
        }
        // An indented code block in a list item, and a fence opened in one, stay code.
        for md in [
            "1. code\n\n        !!! note\n            x\n",
            "- f\n\n    ```\n    !!! note\n        x\n    ```\n",
        ] {
            assert!(!render_markdown(md).contains("admonition"), "{md:?}");
        }
        // Deeply nested quotes and lists are bounded.
        let deep = format!("{}!!! note\n", "> ".repeat(500));
        assert!(!render_markdown(&deep).is_empty());
        let deep: String = (0..300)
            .map(|d| format!("{}- x\n\n", "    ".repeat(d)))
            .collect();
        assert!(!render_markdown(&format!("{deep}*[x]: y\n")).is_empty());
    }

    #[test]
    fn attr_lists_match_python() {
        let cases = [
            (
                "para\n{: .cls #pid }\n",
                "<p class=\"cls\" id=\"pid\">para</p>",
            ),
            (
                "para\n{ .cls }\n",
                "<p class=\"cls\">para</p>",
            ),
            (
                "para {: .inline }\n",
                "<p>para {: .inline }</p>",
            ),
            (
                "## Head {: .h #hid }\n",
                "<h2 class=\"h\" id=\"hid\">Head<a class=\"headerlink\" href=\"#hid\" title=\"Permanent link\"></a></h2>",
            ),
            (
                "## Head {.h data-x=1}\n",
                "<h2 class=\"h\" data-x=\"1\" id=\"head\">Head<a class=\"headerlink\" href=\"#head\" title=\"Permanent link\"></a></h2>",
            ),
            (
                "## Head ## {: .x }\n",
                "<h2 class=\"x\" id=\"head\">Head<a class=\"headerlink\" href=\"#head\" title=\"Permanent link\"></a></h2>",
            ),
            (
                "## Head {: .x } }\n",
                "<h2 id=\"head-x\">Head {: .x } }<a class=\"headerlink\" href=\"#head-x\" title=\"Permanent link\"></a></h2>",
            ),
            (
                "- item\n{: .li }\n",
                "<ul>\n<li class=\"li\">item</li>\n</ul>",
            ),
            (
                "![img](a.png){: width=100 height=\"50\" }\n",
                "<p><img alt=\"img\" height=\"50\" src=\"a.png\" width=\"100\" /></p>",
            ),
            (
                "[link](u){: .btn target=_blank }\n",
                "<p><a class=\"btn\" href=\"u\" target=\"_blank\">link</a></p>",
            ),
            (
                "*em*{: .e } and {x}\n",
                "<p><em class=\"e\">em</em>} and {x</p>",
            ),
            (
                "x `c`{:#cid} y\n",
                "<p>x <code id=\"cid\">c</code> y</p>",
            ),
            (
                "para\n{: .a .b #x #y }\n",
                "<p class=\"a b\" id=\"y\">para</p>",
            ),
            (
                "> quote\n> {: .q }\n",
                "<blockquote>\n<p class=\"q\">quote</p>\n</blockquote>",
            ),
            (
                "| h {: .x } |\n|---|\n| b |\n",
                "<table>\n<thead>\n<tr>\n<th class=\"x\">h</th>\n</tr>\n</thead>\n<tbody>\n<tr>\n<td>b</td>\n</tr>\n</tbody>\n</table>",
            ),
            (
                "Term {: .t }\n:   def\n{: .dd }\n",
                "<dl>\n<dt class=\"t\">Term</dt>\n<dd class=\"dd\">def</dd>\n</dl>",
            ),
            (
                "para\n{: key Checked disabled }\n",
                "<p Checked=\"Checked\" disabled=\"disabled\" key>para</p>",
            ),
            (
                "para\n{: \"quoted\" aé=1 b😀=2 }\n",
                "<p _quoted_ aé=\"1\" b_=\"2\">para</p>",
            ),
            (
                "text {: .x } more\n",
                "<p>text {: .x } more</p>",
            ),
            (
                "Para\n{: #second }\n\n## Second\n",
                "<p id=\"second\">Para</p>\n<h2 id=\"second_1\">Second<a class=\"headerlink\" href=\"#second_1\" title=\"Permanent link\"></a></h2>",
            ),
            (
                "![x](y){: name=getElementById }\n",
                "<p><img alt=\"x\" data-mdv-name=\"getElementById\" src=\"y\" /></p>",
            ),
            (
                "B\n{ data-n=\"&lt;\" title='a&b<' }\n",
                "<p data-n=\"&lt;\" title=\"a&amp;b&lt;\">B</p>",
            ),
        ];
        for (md, want) in cases {
            assert_renders_like(md, want);
        }
        // toc.py drops `data-toc-label` from every heading; the id still comes from the text.
        assert_renders(
            "##### Real title {: data-toc-label=\"Short\" .c }
",
            "<h5 class=\"c\" id=\"real-title\">Real title<a class=\"headerlink\" href=\"#real-title\" title=\"Permanent link\"></a></h5>",
        );
        // Python keeps `<` raw in the id; escaped here, the same value for the browser.
        assert_renders(
            "## x {#a'b\"c<d>}
",
            "<h2 id=\"a'b&quot;c&lt;d&gt;\">x<a class=\"headerlink\" href=\"#a&#x27;b&quot;c&lt;d&gt;\" title=\"Permanent link\"></a></h2>",
        );
    }

    #[test]
    fn heading_class_attribute_keeps_written_order() {
        // `class=` replaces the classes before it; later `.x` append (Python-Markdown 3.11).
        let cases = [
            (
                "# T {: .first class=replace .last }",
                "class=\"replace last\"",
                "t",
            ),
            ("# T {: .a #id .b}", "class=\"a b\"", "id"),
            ("# T {: .first class=replace }", "class=\"replace\"", "t"),
            ("# T {: .a class=\"\" .b }", "class=\"b\"", "t"),
            ("# T {: .a class=\"\" }", "class=\"\"", "t"),
            ("# T {: .a class }", "class", "t"),
            ("# T {: class .b class=z .c }", "class=\"z c\"", "t"),
            (
                "T {: .first class=replace .last }\n=====",
                "class=\"replace last\"",
                "t",
            ),
        ];
        for (md, class, id) in cases {
            assert_renders_like(
                md,
                &format!("<h1 {class} id=\"{id}\">T<a class=\"headerlink\" href=\"#{id}\" title=\"Permanent link\"></a></h1>"),
            );
        }
    }

    #[test]
    fn footnotes_match_python() {
        let cases = [
            (
                "Twice[^a] and again[^a].\n\n[^a]: Same note.\n",
                "<p>Twice<sup id=\"fnref:a\"><a class=\"footnote-ref\" href=\"#fn:a\">1</a></sup> and again<sup id=\"fnref2:a\"><a class=\"footnote-ref\" href=\"#fn:a\">1</a></sup>.</p>\n<div class=\"footnote\">\n<hr />\n<ol>\n<li id=\"fn:a\">\n<p>Same note.&#160;<a class=\"footnote-backref\" href=\"#fnref:a\" title=\"Jump back to footnote 1 in the text\">&#8617;</a><a class=\"footnote-backref\" href=\"#fnref2:a\" title=\"Jump back to footnote 1 in the text\">&#8617;</a></p>\n</li>\n</ol>\n</div>",
            ),
            (
                "Ref[^b] first then[^a] and[^none].\n\n[^a]: A.\n[^b]: B.\n",
                "<p>Ref<sup id=\"fnref:b\"><a class=\"footnote-ref\" href=\"#fn:b\">2</a></sup> first then<sup id=\"fnref:a\"><a class=\"footnote-ref\" href=\"#fn:a\">1</a></sup> and[^none].</p>\n<div class=\"footnote\">\n<hr />\n<ol>\n<li id=\"fn:a\">\n<p>A.&#160;<a class=\"footnote-backref\" href=\"#fnref:a\" title=\"Jump back to footnote 1 in the text\">&#8617;</a></p>\n</li>\n<li id=\"fn:b\">\n<p>B.&#160;<a class=\"footnote-backref\" href=\"#fnref:b\" title=\"Jump back to footnote 2 in the text\">&#8617;</a></p>\n</li>\n</ol>\n</div>",
            ),
            (
                "Multi[^m].\n\n[^m]: First para.\n\n    - list\n",
                "<p>Multi<sup id=\"fnref:m\"><a class=\"footnote-ref\" href=\"#fn:m\">1</a></sup>.</p>\n<div class=\"footnote\">\n<hr />\n<ol>\n<li id=\"fn:m\">\n<p>First para.</p>\n<ul>\n<li>list</li>\n</ul>\n<p><a class=\"footnote-backref\" href=\"#fnref:m\" title=\"Jump back to footnote 1 in the text\">&#8617;</a></p>\n</li>\n</ol>\n</div>",
            ),
            (
                "Weird [^<x>].\n\n[^<x>]: angle\n",
                "<p>Weird <sup id=\"fnref:&lt;x&gt;\"><a class=\"footnote-ref\" href=\"#fn:&lt;x&gt;\">1</a></sup>.</p>\n<div class=\"footnote\">\n<hr />\n<ol>\n<li id=\"fn:&lt;x&gt;\">\n<p>angle&#160;<a class=\"footnote-backref\" href=\"#fnref:&lt;x&gt;\" title=\"Jump back to footnote 1 in the text\">&#8617;</a></p>\n</li>\n</ol>\n</div>",
            ),
        ];
        for (md, want) in cases {
            assert_renders_like(md, want);
        }
    }

    #[test]
    fn list_indentation_follows_python_markdown() {
        // Nested blocks need 4 spaces: less makes a sibling item or ends the list.
        let cases = [
            ("- a\n  - b\n", "<ul>\n<li>a</li>\n<li>b</li>\n</ul>"),
            ("- a\n   - b\n", "<ul>\n<li>a</li>\n<li>b</li>\n</ul>"),
            ("1. a\n   1. b\n", "<ol>\n<li>a</li>\n<li>b</li>\n</ol>"),
            ("- a\n\n  para\n", "<ul>\n<li>a</li>\n</ul>\n<p>para</p>"),
            (
                "- a\n\n - b\n",
                "<ul>\n<li>\n<p>a</p>\n</li>\n<li>\n<p>b</p>\n</li>\n</ul>",
            ),
            (
                "- a\n\n    - b\n      - c\n",
                "<ul>\n<li>\n<p>a</p>\n<ul>\n<li>b</li>\n<li>c</li>\n</ul>\n</li>\n</ul>",
            ),
            (
                "10. a\n\n    para\n",
                "<ol start=\"10\">\n<li>\n<p>a</p>\n<p>para</p>\n</li>\n</ol>",
            ),
            (
                "- a\n\n    para\n\n   after\n",
                "<ul>\n<li>\n<p>a</p>\n<p>para</p>\n</li>\n</ul>\n<p>after</p>",
            ),
            (
                "```\n- a\n  - b\n```\n",
                "<div class=\"codehilite\"><pre><span></span><code>- a\n  - b\n</code></pre></div>",
            ),
        ];
        for (md, want) in cases {
            assert_renders_like(md, want);
        }
        // Deep nesting is bounded and stays linear.
        let deep: String = (0..300)
            .map(|d| {
                format!(
                    "{}- x
",
                    "    ".repeat(d)
                )
            })
            .collect();
        assert!(render_markdown(&deep).contains("<li>x"));
    }

    #[test]
    fn markdown_in_html_blocks_matches_python() {
        let cases = [
            (
                "<div markdown=\"1\">\n*md* inside\n</div>\n",
                "<div>\n<p><em>md</em> inside</p>\n</div>",
            ),
            (
                "<div markdown=\"1\" class=\"x\">\n# Head\n\n- a\n- b\n</div>\n\nafter\n",
                "<div class=\"x\">\n<h1 id=\"head\">Head<a class=\"headerlink\" href=\"#head\" title=\"Permanent link\"></a></h1>\n<ul>\n<li>a</li>\n<li>b</li>\n</ul>\n</div>\n<p>after</p>",
            ),
            (
                "<div markdown=\"1\">*one line*</div>\n",
                "<div>\n<p><em>one line</em></p>\n</div>",
            ),
            (
                "<DIV MARKDOWN=\"block\" id=\"z\">\n*up*\n</DIV>\n",
                "<div id=\"z\">\n<p><em>up</em></p>\n</div>",
            ),
            (
                "<div markdown=1>\n*u*\n</div>\n",
                "<div>\n<p><em>u</em></p>\n</div>",
            ),
            (
                "<div markdown=\"0\">\n*z*\n</div>\n",
                "<div markdown=\"0\">\n*z*\n</div>",
            ),
            (
                "<section markdown=\"1\">\n<div markdown=\"1\">\n*nested*\n</div>\n</section>\n",
                "<section>\n<div>\n<p><em>nested</em></p>\n</div>\n</section>",
            ),
            (
                "<div markdown=\"1\">\n<div>\n*inner raw*\n</div>\n</div>\n",
                "<div>\n<div>\n*inner raw*\n</div>\n</div>",
            ),
            (
                "<div markdown=\"1\">\n```\ncode </div>\n```\n</div>\n",
                "<div>\n<div class=\"codehilite\"><pre><span></span><code>code &lt;/div&gt;\n</code></pre></div>\n\n</div>",
            ),
            (
                "<div markdown=\"1\">\nunclosed *x*\n",
                "<div>\n<p>unclosed <em>x</em></p>\n</div>",
            ),
            (
                "<div markdown=\"1\">\n!!! note\n    inside\n</div>\n",
                "<div>\n<div class=\"admonition note\">\n<p class=\"admonition-title\">Note</p>\n<p>inside</p>\n</div>\n</div>",
            ),
            (
                "<span markdown=\"1\">*inl*</span>\n",
                "<p><span markdown=\"1\"><em>inl</em></span></p>",
            ),
        ];
        for (md, want) in cases {
            assert_renders_like(md, want);
        }
        // Deep nesting is bounded.
        let deep = "<div markdown=\"1\">
"
        .repeat(500);
        assert!(!render_markdown(&format!(
            "{deep}x
"
        ))
        .is_empty());
    }

    #[test]
    fn markdown_zero_content_stays_raw_html() {
        let body = render_markdown("<div markdown=\"0\">\n**x**\n\n<b>y</b>\n</div>\n");
        assert!(body.contains("**x**"), "{body}");
        assert!(!body.contains("<strong>"), "{body}");
        let body = render_markdown(
            "<div markdown=\"1\">\n<div markdown=\"0\">\n**raw**\n\n**also raw**\n</div>\n**md**\n</div>\n",
        );
        assert!(body.contains("**raw**"), "{body}");
        assert!(body.contains("**also raw**"), "{body}");
        assert!(body.contains("<strong>md</strong>"), "{body}");
        assert!(
            !body.contains("<strong>raw") && !body.contains("<strong>also"),
            "{body}"
        );
        assert!(body.trim_end().ends_with("</div>"), "{body}");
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
    fn a_long_run_of_blank_lines_after_a_list_item_renders_in_one_pass() {
        let blanks = "\n".repeat(100_000);
        let body = render_markdown(&format!("- a\n{blanks}text\n"));
        assert!(body.contains("<li>a</li>"), "{body}");
        assert!(body.trim_end().ends_with("<p>text</p>"), "{body}");
    }

    #[test]
    fn a_heading_id_keeps_inline_code_that_has_attributes() {
        let body = render_markdown("## Use `code`{.x}\n\n## Use `code {.x}`\n");
        assert_eq!(heading_ids(&body), ["use-code", "use-code-x"], "{body}");
    }

    #[test]
    fn a_heading_takes_its_attribute_list_before_emphasis_inside_it() {
        // py-md-view output: attr_list walks the tree parent first, so the heading, term or
        // cell takes ` {.z}` before the emphasis reads its tail.
        assert_renders(
            "# c *d*{.y} e {.z}",
            "<h1 class=\"z\" id=\"c-d-e\">c <em class=\"y\">d</em> e<a class=\"headerlink\" href=\"#c-d-e\" title=\"Permanent link\"></a></h1>",
        );
        assert_renders_like(
            "| a |\n|---|\n| c *d*{.y} e {.z} |\n\nTerm *d*{.y} e {.z}\n:   def\n",
            "<table><thead><tr><th>a</th></tr></thead><tbody><tr><td class=\"z\">c <em class=\"y\">d</em> e</td></tr></tbody></table><dl><dt class=\"z\">Term <em class=\"y\">d</em> e</dt><dd>def</dd></dl>",
        );
    }

    #[test]
    fn a_heading_ends_a_list_item_without_a_blank_line() {
        let body = render_markdown("- item\n# Heading\n\n    code\n");
        assert!(body.contains("<code>code\n</code>"), "{body}");
        assert!(!body.contains("<p>code"), "{body}");
    }

    #[test]
    fn a_back_link_exists_for_a_reference_made_in_a_later_footnote() {
        let body = render_markdown("A[^a] and B[^b].\n\n[^a]: one\n\n[^b]: two uses it[^a].\n");
        assert!(
            body.contains("class=\"footnote-backref\" href=\"#fnref2:a\""),
            "{body}"
        );
    }

    #[test]
    fn the_footnote_marker_paragraph_is_replaced_by_the_section() {
        let body = render_markdown("A[^a]\n\n///Footnotes Go Here///\n\nafter\n\n[^a]: one\n");
        assert!(!body.contains("///Footnotes Go Here///"), "{body}");
        assert!(
            body.find("footnote").unwrap_or(usize::MAX) < body.find("after").unwrap_or(0),
            "{body}"
        );
    }

    #[test]
    fn a_footnote_marker_list_item_is_replaced_like_python() {
        let section = "<div class=\"footnote\">\n<hr />\n<ol>\n<li id=\"fn:a\">\n<p>one&#160;<a class=\"footnote-backref\" href=\"#fnref:a\" title=\"Jump back to footnote 1 in the text\">&#8617;</a></p>\n</li>\n</ol>\n</div>";
        let reference =
            "<p>A<sup id=\"fnref:a\"><a class=\"footnote-ref\" href=\"#fn:a\">1</a></sup></p>";
        // Tight: footnotes.py replaces the `<li>` itself, leaving the div straight in the `<ul>`.
        assert_renders_like(
            "A[^a]\n\n- item\n- ///Footnotes Go Here///\n- last\n\n[^a]: one\n",
            &format!("{reference}<ul><li>item</li>{section}<li>last</li></ul>"),
        );
        // Loose: the item's paragraph is replaced, inside the `<li>`.
        assert_renders_like(
            "A[^a]\n\n- item\n\n- ///Footnotes Go Here///\n\n- last\n\n[^a]: one\n",
            &format!(
                "{reference}<ul><li><p>item</p></li><li>{section}</li><li><p>last</p></li></ul>"
            ),
        );
    }

    #[test]
    fn a_tight_item_holding_the_footnote_marker_with_more_is_replaced_like_python() {
        let section = "<div class=\"footnote\">\n<hr />\n<ol>\n<li id=\"fn:a\">\n<p>note&#160;<a class=\"footnote-backref\" href=\"#fnref:a\" title=\"Jump back to footnote 1 in the text\">&#8617;</a></p>\n</li>\n</ol>\n</div>";
        let reference =
            "<p>A<sup id=\"fnref:a\"><a class=\"footnote-ref\" href=\"#fn:a\">1</a></sup></p>";
        // py-md-view output: footnotes.py replaces the `<li>` whose text holds the marker,
        // with its other text and its nested list.
        assert_renders_like(
            "- foo ///Footnotes Go Here///\n\nA[^a]\n\n[^a]: note\n",
            &format!("<ul>{section}</ul>{reference}"),
        );
        assert_renders_like(
            "- ///Footnotes Go Here///\n    - nested\n- other\n\nA[^a]\n\n[^a]: note\n",
            &format!("<ul>{section}<li>other</li></ul>{reference}"),
        );
    }

    #[test]
    fn an_attribute_list_name_on_an_image_is_renamed_like_a_raw_one() {
        let body = render_markdown("![Logo](logo.png){name=preview}");
        assert!(body.contains("data-mdv-name=\"preview\""), "{body}");
        assert!(!body.contains(" name=\"preview\""), "{body}");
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

    #[test]
    fn a_heading_that_ends_a_list_ends_it_for_admonitions_too() {
        // Python-Markdown: the heading ends the list, so the indented note is a code block.
        let body = render_markdown("- item\n# Heading\n\n    !!! note\n        body\n");
        assert!(!body.contains("admonition"), "{body}");
        assert!(body.contains("!!! note"), "{body}");
    }

    #[test]
    fn a_hash_heading_without_a_space_is_a_heading_like_python() {
        let h = |tag: &str, id: &str, text: &str| {
            format!(
                r##"<{tag} id="{id}">{text}<a class="headerlink" href="#{id}" title="Permanent link"></a></{tag}>"##
            )
        };
        assert_renders("#Heading\n", &h("h1", "heading", "Heading"));
        assert_renders("##Sub heading\n", &h("h2", "sub-heading", "Sub heading"));
        assert_renders("#\n", &h("h1", "_1", ""));
        assert_renders("#!\n", &h("h1", "_1", "!"));
        assert_renders("#######x\n", &h("h6", "x", "#x"));
        assert_renders(
            "para line\n#word mid\nmore\n",
            &format!(
                "<p>para line</p>\n{}\n<p>more</p>",
                h("h1", "word-mid", "word mid")
            ),
        );
        // Not at the start of a line, in a fence or in raw HTML: kept as written.
        assert_renders("   #Heading\n", "<p>#Heading</p>");
        assert_renders(
            "```\n#Heading\n```\n",
            "<div class=\"codehilite\"><pre><span></span><code>#Heading\n</code></pre></div>",
        );
        assert_renders("<div>\n#Heading\n</div>\n", "<div>\n#Heading\n</div>");
        assert_renders("<!--\n#x\n-->\n", "<!--\n#x\n-->");
        assert_renders_like(
            "#a|b\n-|-\n1|2\n",
            "<table><thead><tr><th>#a</th><th>b</th></tr></thead><tbody><tr><td>1</td><td>2</td></tr></tbody></table>",
        );
        // hashheader comes before setext headings and ends a lazy block quote line.
        assert_renders(
            "#Heading\n===\n",
            &format!("{}\n<p>===</p>", h("h1", "heading", "Heading")),
        );
        assert_renders(
            "> a\n#b\n",
            &format!(
                "<blockquote>\n<p>a</p>\n</blockquote>\n{}",
                h("h1", "b", "b")
            ),
        );
        // The heading ends the list, so the indented note after it is code.
        assert_renders_like(
            "- item\n#Heading\n    !!! note\n        body\n",
            &format!(
                "<ul><li>item</li></ul>{}<div class=\"codehilite\"><pre><span></span><code>!!! note\n    body\n</code></pre></div>",
                h("h1", "heading", "Heading")
            ),
        );
    }

    #[test]
    fn closing_hashes_are_read_like_python() {
        // Expected values are py-md-view's render_markdown output.
        let h = |text: &str| {
            let id = slugify(text);
            let id = if id.is_empty() { "_1".to_string() } else { id };
            format!(
                r##"<h1 id="{id}">{text}<a class="headerlink" href="#{id}" title="Permanent link"></a></h1>"##
            )
        };
        for md in [
            "#Heading#\n",
            "# Heading#\n",
            "# Heading #\n",
            "# Heading ##\n",
        ] {
            assert_renders(md, &h("Heading"));
        }
        assert_renders("#a##b#\n", &h("a##b"));
        assert_renders(
            "#`x#`#\n",
            r##"<h1 id="x"><code>x#</code><a class="headerlink" href="#x" title="Permanent link"></a></h1>"##,
        );
        assert_renders("# a\\##\n", &h("a#"));
        assert_renders("# a\\\\##\n", &h("a\\"));
        // Spaces after the hashes keep them, as text.
        assert_renders("# Heading# \n", &h("Heading#"));
        assert_renders("# Heading # \n", &h("Heading #"));
        assert_renders("#  ##  \n", &h("##"));
        assert_renders("# #\n", &h(""));
        assert_renders(
            "text\n# Mid#\nmore\n",
            &format!("<p>text</p>\n{}\n<p>more</p>", h("Mid")),
        );
        assert_renders(
            "```\n#a#\n```\n",
            "<div class=\"codehilite\"><pre><span></span><code>#a#\n</code></pre></div>",
        );
    }

    #[test]
    fn hash_lines_in_block_quotes_and_list_items_are_read_like_python() {
        // Expected values are py-md-view's render_markdown output, whitespace between tags aside.
        let h = |id: &str| {
            format!(
                r##"<h1 id="{id}">{id}<a class="headerlink" href="#{id}" title="Permanent link"></a></h1>"##
            )
        };
        let (a, b) = (h("a"), h("b"));
        let quote = |inner: &str| format!("<blockquote>{inner}</blockquote>");
        let item = |inner: &str| format!("<ul><li>{inner}</li></ul>");
        // In a block quote, any line, even mid-paragraph.
        assert_renders_like("> #b\n", &quote(&b));
        assert_renders_like(">#b\n", &quote(&b));
        assert_renders_like("> > #b\n", &quote(&quote(&b)));
        assert_renders_like("> a\n> #b\n> c\n", &quote(&format!("<p>a</p>{b}<p>c</p>")));
        assert_renders_like("> # b#\n", &quote(&b));
        assert_renders_like("> #b\n> ===\n", &quote(&format!("{b}<p>===</p>")));
        assert_renders_like("> - a\n> #b\n", &quote(&format!("<ul><li>a</li></ul>{b}")));
        // In a list item, its first line and lines indented four spaces after a blank line.
        assert_renders_like("- #b\n", &item(&b));
        assert_renders_like("-  #b\n", &item(&b));
        assert_renders_like("1. #b\n", &format!("<ol><li>{b}</li></ol>"));
        assert_renders_like("- a\n- #b\n", &format!("<ul><li>a</li><li>{b}</li></ul>"));
        assert_renders_like("> - #b\n", &quote(&item(&b)));
        assert_renders_like("- > #b\n", &item(&quote(&b)));
        assert_renders_like("- a\n    - #b\n", &item(&format!("a\n{}", item(&b))));
        assert_renders_like("- a\n\n    #b\n", &item(&format!("<p>a</p>{b}")));
        assert_renders_like("- a\n\n\t#b\n", &item(&format!("<p>a</p>{b}")));
        assert_renders_like(
            "- a\n\n    c\n    #b\n",
            &item(&format!("<p>a</p><p>c</p>{b}")),
        );
        assert_renders_like(
            "- a\n\n    #b\n    c\n",
            &item(&format!("<p>a</p>{b}<p>c</p>")),
        );
        assert_renders_like("- > a\n  > #b\n", &item(&quote(&format!("<p>a</p>{b}"))));
        assert_renders_like(
            "- a\n    - b\n    #a\n",
            &format!("<ul><li>a\n<ul><li>b</li></ul>{a}</li></ul>"),
        );
        // Kept as text: an item's later lines, a line with spaces left over, code.
        assert_renders_like("- a\n    #b\n", &item("a\n#b"));
        assert_renders_like("- a\n  #b\n", &item("a\n#b"));
        assert_renders_like("- a\n\n  #b\n", "<ul><li>a</li></ul><p>#b</p>");
        assert_renders_like("- a\n\n     #b\n", &item("<p>a</p><p>#b</p>"));
        assert_renders_like("1. a\n\n   #b\n", "<ol><li>a</li></ol><p>#b</p>");
        assert_renders_like(">  #b\n", &quote("<p>#b</p>"));
        assert_renders_like(
            "    > #b\n",
            "<div class=\"codehilite\"><pre><span></span><code>&gt; #b\n</code></pre></div>",
        );
    }

    #[test]
    fn hash_lines_in_definitions_and_footnotes_are_read_like_python() {
        // Expected values are py-md-view's render_markdown output, whitespace between tags aside.
        let b = r##"<h1 id="b">b<a class="headerlink" href="#b" title="Permanent link"></a></h1>"##;
        let dd = |inner: &str| format!("<dl><dt>Term</dt><dd>{inner}</dd></dl>");
        // Any line of a definition: its first, a later one, mid-paragraph, after a blank line.
        for md in [
            "Term\n: #b\n",
            "Term\n:  #b\n",
            "Term\n:   #b\n",
            "Term\n:\t#b\n",
            "Term\n: # b#\n",
        ] {
            assert_renders_like(md, &dd(b));
        }
        assert_renders_like("Term\n: a\n    #b\n", &dd(&format!("a{b}")));
        assert_renders_like("Term\n: a\n    c\n    #b\n", &dd(&format!("a\nc{b}")));
        assert_renders_like("Term\n: a\n\n    #b\n", &dd(&format!("<p>a</p>{b}")));
        assert_renders_like("Term\n: a\n\n\t#b\n", &dd(&format!("<p>a</p>{b}")));
        assert_renders_like(
            "Term\n: a\n\n    #b\n    c\n",
            &dd(&format!("<p>a</p>{b}<p>c</p>")),
        );
        assert_renders_like(
            "Term\n: a\n\n    c\n    #b\n",
            &dd(&format!("<p>a</p><p>c</p>{b}")),
        );
        assert_renders_like("Term\n: - #b\n", &dd(&format!("<ul><li>{b}</li></ul>")));
        assert_renders_like(
            "Term\n: a\n\n    > #b\n",
            &dd(&format!("<p>a</p><blockquote>{b}</blockquote>")),
        );
        assert_renders_like(
            "> Term\n> : #b\n",
            &format!("<blockquote>{}</blockquote>", dd(b)),
        );
        // Four spaces after the colon are too many; a line with a space left over stays text.
        assert_renders_like("Term\n:    #b\n", &dd("#b"));
        assert_renders_like("Term\n: a\n     #b\n", &dd("a\n#b"));
        // Any line of a footnote definition.
        let footnote = |inner: &str| {
            format!(
                r##"<p>x<sup id="fnref:1"><a class="footnote-ref" href="#fn:1">1</a></sup></p><div class="footnote"><hr /><ol><li id="fn:1">{inner}<p><a class="footnote-backref" href="#fnref:1" title="Jump back to footnote 1 in the text">&#8617;</a></p></li></ol></div>"##
            )
        };
        for md in ["[^1]: #b\n", "[^1]:#b\n", "[^1]:  #b\n", "[^1]:\t#b\n"] {
            assert_renders_like(&format!("{md}\nx[^1]\n"), &footnote(b));
        }
        for md in ["[^1]: a\n    #b\n", "[^1]: a\n\n    #b\n"] {
            assert_renders_like(
                &format!("{md}\nx[^1]\n"),
                &footnote(&format!("<p>a</p>{b}")),
            );
        }
        assert_renders_like(
            "[^1]: a\n    c\n    #b\n\nx[^1]\n",
            &footnote(&format!("<p>a\nc</p>{b}")),
        );
        assert_renders_like(
            "[^1]: a\n\n    c\n    #b\n\nx[^1]\n",
            &footnote(&format!("<p>a</p><p>c</p>{b}")),
        );
        assert_renders_like(
            "> [^1]: #b\n\nx[^1]\n",
            &format!("<blockquote></blockquote>{}", footnote(b)),
        );
    }

    #[test]
    fn a_multi_line_setext_heading_is_a_paragraph_like_python() {
        // Expected values are py-md-view's render_markdown output.
        assert_renders("a\nb\n===\n", "<p>a\nb\n===</p>");
        assert_renders("a\nb\n=\n", "<p>a\nb\n=</p>");
        assert_renders("a\nb\n--\n", "<p>a\nb\n--</p>");
        assert_renders("a\nb\n---\n", "<p>a\nb</p>\n<hr />");
        assert_renders("a\nb\n---  \n", "<p>a\nb</p>\n<hr />");
        assert_renders("a\nb\n===\nc\n", "<p>a\nb\n===\nc</p>");
        assert_renders(
            "> a\n> b\n> ===\n",
            "<blockquote>\n<p>a\nb\n===</p>\n</blockquote>",
        );
        assert_renders(
            "> a\n> b\n> ---\n",
            "<blockquote>\n<p>a\nb</p>\n<hr />\n</blockquote>",
        );
        // One line of text is still a heading.
        assert_renders(
            "a\n===\nb\n",
            "<h1 id=\"a\">a<a class=\"headerlink\" href=\"#a\" title=\"Permanent link\"></a></h1>\n<p>b</p>",
        );
    }

    /// todo.md T2.1, bullet by bullet: (case, markdown, markup present, markup absent).
    #[test]
    fn dialect_matches_python_markdown() {
        let cases: &[(&str, &str, &[&str], &[&str])] = &[
            (
                "no strikethrough",
                "~~x~~\n",
                &["<p>~~x~~</p>"],
                &["<del>", "<s>"],
            ),
            (
                "no smart quotes",
                "\"a\"\n",
                &["<p>\"a\"</p>"],
                &["\u{201C}", "\u{201D}", "&ldquo;", "&rdquo;"],
            ),
            (
                "no smart dashes",
                "a -- b --- c\n",
                &["a -- b --- c"],
                &["\u{2013}", "\u{2014}", "&ndash;", "&mdash;"],
            ),
            (
                "angle autolink",
                "<https://x>\n",
                &[r#"<a href="https://x">https://x</a>"#],
                &[],
            ),
            (
                "no bare-URL autolink",
                "see https://x now\n",
                &["<p>see https://x now</p>"],
                &["<a "],
            ),
            ("no mark", "==mark==\n", &["<p>==mark==</p>"], &["<mark>"]),
            (
                "no GitHub alert",
                "> [!NOTE]\n> body\n",
                &["<blockquote>", "[!NOTE]"],
                &["admonition", "markdown-alert"],
            ),
            (
                "table",
                "| a |\n|---|\n| b |\n",
                &["<table>", "<thead>", "<tr>", "<th>a</th>", "<td>b</td>"],
                &[],
            ),
            (
                "table alignment",
                "| a | b |\n|:-|-:|\n| c | d |\n",
                &[
                    r#"<th style="text-align: left">a</th>"#,
                    r#"<th style="text-align: right">b</th>"#,
                    r#"<td style="text-align: left">c</td>"#,
                    r#"<td style="text-align: right">d</td>"#,
                ],
                &["text-align: left;", "text-align: right;"],
            ),
            (
                "heading attributes",
                "## Title {: .x #y }\n",
                &[r#"<h2 class="x" id="y">Title"#],
                &["{:"],
            ),
            (
                "tight task list",
                "- [ ] open\n- [x] done\n",
                &[
                    r#"<li class="task-item"><input type="checkbox" disabled> open</li>"#,
                    r#"<li class="task-item"><input type="checkbox" disabled checked> done</li>"#,
                ],
                &["[ ]", "[x]"],
            ),
            (
                "loose task list keeps the brackets",
                "- [ ] open\n\n- [x] done\n",
                &["<p>[ ] open</p>", "<p>[x] done</p>"],
                &["<input", "task-item"],
            ),
            (
                "footnote",
                "x[^1]\n\n[^1]: note\n",
                &[r##"<sup id="fnref:1"><a class="footnote-ref" href="#fn:1">1</a></sup>"##],
                &["[^1]"],
            ),
            (
                "definition list",
                "Term\n:   Definition\n",
                &["<dl>", "<dt>Term</dt>", "<dd>Definition</dd>", "</dl>"],
                &[],
            ),
            ("hard break", "a  \nb\n", &["a<br />\nb"], &[]),
            (
                "HTML comment",
                "a\n\n<!-- hidden -->\n\nb\n",
                &["<p>a</p>", "<p>b</p>"],
                &[">hidden", "hidden<", "<p><!--"],
            ),
        ];
        for (case, md, present, absent) in cases {
            let body = render_markdown(md);
            for want in *present {
                assert!(body.contains(want), "{case}: missing {want:?} in {body:?}");
            }
            for unwanted in *absent {
                assert!(
                    !body.contains(unwanted),
                    "{case}: found {unwanted:?} in {body:?}"
                );
            }
        }
    }
}
