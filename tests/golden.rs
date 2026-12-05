use md_view::markdown_render::render_markdown;
use std::path::Path;

/// Whitespace between tags is not compared: Python-Markdown and pulldown-cmark break lines differently.
/// Inside `<pre>` it is content (code indentation), so it is kept there.
fn normalise(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut rest = html.trim();
    let mut in_pre = 0usize;
    while let Some(gt) = tag_end(rest) {
        let segment = &rest[..=gt];
        out.push_str(segment);
        let tag = segment[segment.find('<').unwrap_or(0)..].to_ascii_lowercase();
        let named = |prefix: &str| {
            tag.strip_prefix(prefix)
                .is_some_and(|t| t.starts_with(['>', ' ', '\t', '\n']))
        };
        if named("<pre") {
            in_pre += 1;
        } else if named("</pre") {
            in_pre = in_pre.saturating_sub(1);
        }
        let after = &rest[gt + 1..];
        let trimmed = after.trim_start();
        rest = if in_pre == 0 && trimmed.starts_with('<') {
            trimmed
        } else {
            after
        };
    }
    out.push_str(rest);
    out
}

/// Where the next tag ends: its `>`, not one inside a quoted attribute value.
fn tag_end(html: &str) -> Option<usize> {
    let start = html.find('<')?;
    let mut quote = None;
    for (i, c) in html[start..].char_indices() {
        match (quote, c) {
            (Some(q), _) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(c),
            (None, '>') => return Some(start + i),
            _ => {}
        }
    }
    None
}

/// Every `tests/golden/<name>.md` renders to `tests/golden/<name>.html` (see `tests/golden/README`).
#[test]
fn fixtures_render_to_their_expected_html() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("golden");
    let actual_dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("golden");
    std::fs::create_dir_all(&actual_dir).unwrap();
    let mut inputs: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "md"))
        .collect();
    inputs.sort();
    assert!(
        inputs.len() >= 10,
        "fixtures missing from {}",
        dir.display()
    );

    let mut failed = Vec::new();
    for input in &inputs {
        // A checkout with core.autocrlf turns the committed LF files into CRLF.
        let read = |p: &Path| std::fs::read_to_string(p).map(|s| s.replace("\r\n", "\n"));
        let actual = render_markdown(&read(input).unwrap());
        let name = input.file_stem().unwrap().to_string_lossy().into_owned();
        let expected = read(&input.with_extension("html")).unwrap_or_default();
        if normalise(&actual) != normalise(&expected) {
            let out = actual_dir.join(format!("{name}.html"));
            std::fs::write(&out, format!("{actual}\n")).unwrap();
            failed.push(format!("{name} (actual output: {})", out.display()));
        }
    }
    assert!(failed.is_empty(), "golden mismatch: {failed:#?}");
}

#[test]
fn normaliser_ignores_only_whitespace_between_tags() {
    assert_eq!(normalise("<p>a</p>\n\n<p>b</p>\n"), "<p>a</p><p>b</p>");
    assert_ne!(normalise("<p>a b</p>"), normalise("<p>a  b</p>"));
    assert_ne!(normalise("<p>a</p>"), normalise("<p>b</p>"));
    // Indentation in code is content.
    assert_ne!(
        normalise("<pre><code><span>a</span>\n    <span>b</span></code></pre>"),
        normalise("<pre><code><span>a</span>\n<span>b</span></code></pre>")
    );
    // A `>` inside an attribute value does not end the tag.
    assert_ne!(
        normalise("<p title=\"a> <b\">x</p>"),
        normalise("<p title=\"a><b\">x</p>")
    );
    // A `</pre>` inside an attribute value does not end the block.
    assert_ne!(
        normalise("<pre><span title=\"</pre>\">a</span>    <span>b</span></pre>"),
        normalise("<pre><span title=\"</pre>\">a</span><span>b</span></pre>")
    );
    assert_eq!(
        normalise("<pre class=\"x\">a\n <b>c</b></pre>\n<p>d</p>"),
        "<pre class=\"x\">a\n <b>c</b></pre><p>d</p>"
    );
}

#[test]
fn test_mermaid_fence_cases_ported_from_python() {
    let diagrams = |text: &str| render_markdown(text).matches("class=\"mermaid\"").count();

    // 1. Top level fence
    assert_eq!(diagrams("```mermaid\ngraph TD; A-->B\n```\n"), 1);

    // 2. Fence inside longer backtick block stays code
    let text2 = "````markdown\n```mermaid\ngraph TD; A-->B\n```\n````\n";
    assert_eq!(diagrams(text2), 0);
    assert!(render_markdown(text2).contains("<code>"));

    // 3. Diagram after code block still renders
    let text3 = "```python\nx = 1\n```\n\n```mermaid\ngraph TD\n```\n";
    assert_eq!(diagrams(text3), 1);

    // 4. Inline triple backticks do not open a block
    let text4 = "Use ```code``` here.\n\n```mermaid\ngraph TD\n```\n";
    assert_eq!(diagrams(text4), 1);
}

#[test]
fn test_raw_html_passthrough_and_sanitizer() {
    let snippets = [
        r#"<p align="center">centered</p>"#,
        r#"<details><summary>summary</summary>details body</details>"#,
        r#"<kbd>Ctrl</kbd>+<kbd>C</kbd>"#,
        r#"<svg width="100" height="100"><circle cx="50" cy="50" r="40" stroke="black" stroke-width="3" fill="red" /></svg>"#,
        r#"<img width="200" src="image.png" alt="test">"#,
    ];

    for snippet in snippets {
        let body = render_markdown(snippet);
        assert!(
            body.contains(snippet) || body.contains(&snippet.replace('\"', "&quot;")),
            "snippet should pass through: {}",
            snippet
        );
    }
}
