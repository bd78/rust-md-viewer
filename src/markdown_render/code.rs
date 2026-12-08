//! Code blocks: codehilite's markup, highlighted by syntect, and mermaid diagrams.

use crate::html;
use regex::Regex;
use std::sync::LazyLock;
use syntect::parsing::SyntaxSet;

static SYNTAX_SET: LazyLock<SyntaxSet> = LazyLock::new(SyntaxSet::load_defaults_newlines);

/// Class names on highlighted code; page.rs builds its colour rules with the same style.
pub const CLASS_STYLE: syntect::html::ClassStyle = syntect::html::ClassStyle::Spaced;

/// markdown_render.py's `MERMAID_FENCE`, on the info string: `mermaid`, `{.mermaid}`, `{ mermaid }`…
pub(super) static MERMAID_INFO: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"(?i)^(?:\{ *\.?)?mermaid\b").ok());

/// Wraps mermaid source in the element mermaid.js looks for (markdown_render.py).
pub fn mermaid_block(source: &str) -> String {
    let escaped = html::escape(source.trim());
    format!(
        r#"<div class="mermaid-figure"><pre class="mermaid" data-src="{}">{}</pre></div>"#,
        escaped, escaped
    )
}

/// The HTML of a code block with the info string `info`: a mermaid diagram, or codehilite's
/// markup, highlighted when a language is given.
pub(super) fn code_block_html(info: &str, code: &str) -> String {
    let lang_str = info.split_whitespace().next().unwrap_or("");
    if MERMAID_INFO.as_ref().is_some_and(|re| re.is_match(info)) {
        return mermaid_block(code);
    }
    let plain = || {
        format!(
            r#"<div class="codehilite"><pre><span></span><code>{}</code></pre></div>"#,
            html::escape(code)
        )
    };
    if lang_str.is_empty() || code.len() > 1_000_000 || code.lines().any(|l| l.len() > 100_000) {
        return plain();
    }
    let syntax = SYNTAX_SET
        .find_syntax_by_token(lang_str)
        .unwrap_or_else(|| SYNTAX_SET.find_syntax_plain_text());
    let mut html_generator =
        syntect::html::ClassedHTMLGenerator::new_with_class_style(syntax, &SYNTAX_SET, CLASS_STYLE);
    for line in code.lines() {
        let line_with_nl = format!("{}\n", line);
        if html_generator
            .parse_html_for_line_which_includes_newline(&line_with_nl)
            .is_err()
        {
            return plain();
        }
    }
    format!(
        r#"<div class="codehilite"><pre><span></span><code>{}</code></pre></div>"#,
        html_generator.finalize()
    )
}
