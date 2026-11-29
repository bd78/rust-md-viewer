//! Page HTML assembly (port of page.py and styles.py).

use crate::config::{style_bg, style_label};

/// Assembles the full HTML page shell matching py-md-view's page.py.
pub fn build_page(style: &str, font: &str, zoom: f64, csv_aligned: bool) -> String {
    let bg = style_bg(style);
    let label = style_label(style);
    let zoom_str = format!("{:.2}", zoom);
    format!(
        r#"<!DOCTYPE html>
<html>
<head>
<meta charset="utf-8">
<style>
:root {{
    --bg: {bg};
}}
body {{
    background-color: var(--bg);
    font-family: {font}, sans-serif;
    margin: 0;
    padding: 20px;
}}
</style>
</head>
<body>
<div id="content">
    <h1>md-view</h1>
    <p>Style: {style} ({label}), Font: {font}, Zoom: {zoom_str}, CSV Aligned: {csv_aligned}</p>
</div>
</body>
</html>"#,
        bg = bg,
        style = style,
        label = label,
        font = font,
        zoom_str = zoom_str,
        csv_aligned = csv_aligned
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_build_page() {
        let html = build_page("github-ext", "system", 1.0, false);
        assert!(html.contains("md-view"));
        assert!(html.contains("github-ext"));
    }
}
