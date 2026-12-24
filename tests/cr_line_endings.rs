//! CR-only and CRLF line endings must render exactly like LF: Python-Markdown reads the
//! source with `splitlines()`, while every pass here splits on '\n' alone. Before the
//! fix a lone CR made the whole document look like one line: a fence never closed, an
//! admonition was missed and a list read loose (the Notepad "no line break" report).

use md_view::documents::read_text;
use md_view::markdown_render::render_markdown;

/// `template` uses LF endings; rendering it with CR or CRLF instead must give the
/// same HTML, and no output may carry a '\r' through.
fn assert_same_under_all_endings(template: &str) {
    let lf = render_markdown(template);
    assert!(!lf.contains('\r'), "LF output carries a CR: {lf:?}");
    for (name, converted) in [
        ("CR", template.replace('\n', "\r")),
        ("CRLF", template.replace('\n', "\r\n")),
    ] {
        let got = render_markdown(&converted);
        assert_eq!(
            got, lf,
            "{name} endings must render like LF for {template:?}"
        );
    }
}

#[test]
fn paragraphs_and_hard_breaks_render_like_lf() {
    assert_same_under_all_endings("alpha\nbeta\n");
    assert_same_under_all_endings("alpha  \nbeta\n");
    assert_same_under_all_endings("one\n\ntwo\n");
    // A hard break at the very end of a document is dropped, under every ending.
    assert_same_under_all_endings("alpha  \n");
}

#[test]
fn a_cr_only_fenced_code_block_closes() {
    // The reported bug: a closing fence terminated by a lone CR was invisible, so the
    // code block ran to the end of the document and swallowed everything after it.
    let body = render_markdown("```\r\ncode\r```\r\n\r\nafter\r");
    assert!(body.contains("<code>code\n</code>"), "{body}");
    assert!(
        body.contains("after"),
        "content after the fence was swallowed: {body}"
    );
    assert!(!body.contains('\r'), "{body:?}");
    assert_same_under_all_endings("```\ncode\n```\n");
}

#[test]
fn a_cr_only_list_stays_tight() {
    // python_looseness builds its `line_starts` from '\n' alone; a CR-only document
    // read as one line turned every list loose.
    let body = render_markdown("- a\r- b\r");
    assert!(!body.contains("<li>\n<p>"), "list turned loose: {body}");
    assert_same_under_all_endings("- a\n- b\n");
}

#[test]
fn a_cr_only_admonition_is_recognised() {
    // admonition::preprocess splits on '\n'; with CR the "!!! note" line was never seen
    // and the marker leaked into a plain paragraph.
    let body = render_markdown("!!! note\r    body\r");
    assert!(body.contains("admonition note"), "{body}");
    assert!(
        !body.contains("!!!"),
        "admonition marker left in the output: {body}"
    );
    assert_same_under_all_endings("!!! note\n    body\n");
}

#[test]
fn mixed_endings_in_one_document() {
    // CRLF and CR endings interleaved: before the fix the unclosed CR fence swallowed
    // the rest of the document and the list went loose.
    let mixed = "# Title\r\n\r\npara one\rpara two\r\n\r\n- item a\r- item b\r\n\r\n```\r\ncode here\r```\r\n\r\n# Second\r\n\r\nafter\r";
    let body = render_markdown(mixed);
    let lf = render_markdown(&mixed.replace("\r\n", "\n").replace('\r', "\n"));
    assert_eq!(body, lf, "mixed endings must render like the LF document");
    assert!(
        body.contains("Second") && body.contains("after"),
        "tail swallowed: {body}"
    );
    assert!(body.contains("<code>code here\n</code>"), "{body}");
    assert!(!body.contains("<p>item a</p>"), "list turned loose: {body}");
    assert!(!body.contains('\r'), "{body:?}");
}

#[test]
fn other_blocks_render_like_lf_under_cr_and_crlf() {
    // Guards for the constructs that already worked, so the fix must not regress them.
    assert_same_under_all_endings("| h |\n|---|\n| b |\n");
    assert_same_under_all_endings("> one\n> two\n");
    assert_same_under_all_endings("Title\n===\n\ntext\n");
    assert_same_under_all_endings("para\n{: .cls }\n");
    assert_same_under_all_endings("[x]: /a\n\n[x] link\n");
    assert_same_under_all_endings("<div markdown=\"1\">\n*a*\n</div>\n");
}

#[test]
fn a_cr_only_file_renders_end_to_end() {
    // documents::read_text does not normalise newlines, so the CR-only text reaches the
    // renderer as-is; the result must match the same document with LF endings.
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("cr-only.md");
    std::fs::write(&path, b"# Heading\rline one\rline two\r\r- alpha\rbeta\r\n").unwrap();
    let text = read_text(&path).unwrap();
    let body = render_markdown(&text);
    let lf = render_markdown(&text.replace("\r\n", "\n").replace('\r', "\n"));
    assert_eq!(body, lf);
    assert!(body.contains("Heading"), "{body}");
    assert!(!body.contains("<p>alpha"), "list turned loose: {body}");
    assert!(!body.contains('\r'), "{body:?}");
}
