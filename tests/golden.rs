use md_view::markdown_render::render_markdown;
use std::path::Path;

#[test]
fn test_golden_demo_markdown() {
    let demo_path = Path::new(r"E:\dev\perso\py-md-view\samples\demo.md");
    if !demo_path.exists() {
        return;
    }
    let content = std::fs::read_to_string(demo_path).expect("read demo.md");
    let (body, _toc) = render_markdown(&content);

    // Verify key elements from demo.md render correctly
    assert!(body.contains("class=\"mermaid\"") || body.contains("mermaid"));
    assert!(body.contains("table") || body.contains("task-item") || body.contains("codehilite"));
}

#[test]
fn test_golden_samples_discovery() {
    let samples_dir = Path::new(r"E:\dev\perso\py-md-view\samples");
    if samples_dir.exists() {
        let entries = std::fs::read_dir(samples_dir).expect("read samples");
        let mut count = 0;
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|s| s.to_str()) == Some("md") {
                count += 1;
                let text = std::fs::read_to_string(&path).expect("read sample md");
                let (body, _toc) = render_markdown(&text);
                assert!(
                    !body.is_empty(),
                    "rendered body should not be empty for {:?}",
                    path
                );
            }
        }
        assert!(count > 0, "should find at least one sample markdown file");
    }
}

#[test]
fn test_mermaid_fence_cases_ported_from_python() {
    let diagrams = |text: &str| {
        let (body, _) = render_markdown(text);
        body.matches("class=\"mermaid\"").count()
    };

    // 1. Top level fence
    assert_eq!(diagrams("```mermaid\ngraph TD; A-->B\n```\n"), 1);

    // 2. Fence inside longer backtick block stays code
    let text2 = "````markdown\n```mermaid\ngraph TD; A-->B\n```\n````\n";
    let (body2, _) = render_markdown(text2);
    assert_eq!(diagrams(text2), 0);
    assert!(body2.contains("<code>"));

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
        let (body, _) = render_markdown(snippet);
        // Verify the raw HTML constructs pass through in the rendered body
        assert!(
            body.contains(snippet) || body.contains(&snippet.replace('\"', "&quot;")),
            "snippet should pass through: {}",
            snippet
        );
    }
}
