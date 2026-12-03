//! Turns a file into the pieces the page needs (port of documents.py's `document_parts`).

use crate::documents::{
    classify, cut_note, human_size, parse_delimited, read_text, render_delimited, suffix,
    svg_dimensions, Kind,
};
use crate::html::{escape, thousands};
use crate::markdown_render::render_markdown;
use crate::security::file_url;
use std::path::{Path, PathBuf};

/// What `build_page` needs from a document, as documents.py's `document_parts` dict.
#[derive(Debug, Clone, PartialEq)]
pub struct DocParts {
    pub body: String,
    /// "doc" or "image" (Python's "mermaid" mode waits for mermaid.js).
    pub mode: &'static str,
    pub subtitle: String,
    /// The folder relative links resolve against (`<base href>`).
    pub base: Option<PathBuf>,
    pub vector: bool,
    pub view_box: Option<(f64, f64)>,
    pub csv: bool,
}

impl DocParts {
    fn doc(body: String, subtitle: String, path: &Path) -> Self {
        DocParts {
            body,
            mode: "doc",
            subtitle,
            base: path.parent().map(Path::to_path_buf),
            vector: false,
            view_box: None,
            csv: false,
        }
    }
}

/// Parses `path` (absolute, a regular file) into page parts; the caller checks it exists.
/// Fails only when the file cannot be read.
// shortcut: Mermaid files and fences show a notice or the raw source; they need mermaid.js (T3.3).
pub fn document_parts(path: &Path, csv_align: bool) -> std::io::Result<DocParts> {
    let kind = classify(path);
    let ext = suffix(path);
    if kind == Kind::Raster || (kind == Kind::Svg && ext != ".svgz") {
        let checker =
            [".png", ".gif", ".webp", ".svg", ".ico", ".apng", ".avif"].contains(&ext.as_str());
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        // Served by the custom protocol, never inlined: an SVG's scripts must not run in a page
        // that can call the host, and an <img> never runs them.
        let body = format!(
            r#"<img id="imgview" class="imgview{}" src="{}" alt="{}">"#,
            if checker { " checker" } else { "" },
            escape(&file_url(path)),
            escape(&name)
        );
        let subtitle = std::fs::metadata(path)
            .map(|m| human_size(m.len()))
            .unwrap_or_default();
        let vector = kind == Kind::Svg;
        return Ok(DocParts {
            body,
            mode: "image",
            subtitle,
            base: None,
            vector,
            view_box: if vector { svg_dimensions(path) } else { None },
            csv: false,
        });
    }
    let text = read_text(path)?;
    let note = cut_note(path);
    Ok(match kind {
        Kind::Markdown => DocParts::doc(render_markdown(&text).0, note, path),
        Kind::Csv => {
            let (rows, width, delimiter, truncated) = parse_delimited(&text, &ext);
            let body = render_delimited(&rows, width, delimiter, csv_align, truncated);
            let size = format!("{} × {}", thousands(rows.len()), width);
            let subtitle = [size, note]
                .into_iter()
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(" · ");
            DocParts {
                csv: true,
                ..DocParts::doc(body, subtitle, path)
            }
        }
        // shortcut: .svgz is gzip and needs decompressing first; shown as a notice until a gzip decoder is added.
        Kind::Svg | Kind::Raster | Kind::Mermaid => DocParts::doc(
            format!(
                r#"<div class="csv-info">Preview of {} files is not implemented yet.</div>"#,
                escape(&ext)
            ),
            note,
            path,
        ),
        Kind::Text => DocParts::doc(
            format!("<pre><code>{}</code></pre>", escape(&text)),
            note,
            path,
        ),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markdown_and_text_resolve_against_their_folder() {
        let dir = tempfile::tempdir().unwrap();
        let md = dir.path().join("a.md");
        std::fs::write(&md, "# Title\n").unwrap();
        let parts = document_parts(&md, false).unwrap();
        assert!(parts.body.contains("<h1"));
        assert_eq!(
            (parts.mode, parts.base.as_deref()),
            ("doc", Some(dir.path()))
        );
        let txt = dir.path().join("a.txt");
        std::fs::write(&txt, "<b>x</b>").unwrap();
        assert_eq!(
            document_parts(&txt, false).unwrap().body,
            "<pre><code>&lt;b&gt;x&lt;/b&gt;</code></pre>"
        );
        assert!(document_parts(&dir.path().join("none.md"), false).is_err());
    }

    #[test]
    fn images_are_served_by_the_protocol_never_inlined() {
        let dir = tempfile::tempdir().unwrap();
        let svg = dir.path().join("a.svg");
        std::fs::write(&svg, r#"<svg onload="x()" viewBox="0 0 40 20"></svg>"#).unwrap();
        let parts = document_parts(&svg, false).unwrap();
        assert_eq!(parts.mode, "image");
        assert!(parts.vector && parts.view_box == Some((40.0, 20.0)));
        assert!(!parts.body.contains("<svg") && !parts.body.contains("data:"));
        assert!(parts
            .body
            .contains(r#"id="imgview" class="imgview checker""#));
        assert!(parts.body.contains(&escape(&file_url(&svg))));
        let jpg = dir.path().join("a.JPG");
        std::fs::write(&jpg, [0xFF, 0xD8, 0xFF]).unwrap();
        let parts = document_parts(&jpg, false).unwrap();
        assert!(parts.body.contains(r#"class="imgview""#), "{}", parts.body);
        assert_eq!((parts.subtitle.as_str(), parts.base), ("3 B", None));
    }

    #[test]
    fn csv_has_its_size_in_the_subtitle() {
        let dir = tempfile::tempdir().unwrap();
        let csv = dir.path().join("t.csv");
        std::fs::write(&csv, "a,b\n1,2\n3,4\n").unwrap();
        let parts = document_parts(&csv, false).unwrap();
        assert!(parts.csv);
        assert_eq!(parts.subtitle, "3 × 2");
    }

    #[test]
    fn svgz_shows_a_notice_not_a_broken_image() {
        let dir = tempfile::tempdir().unwrap();
        let svgz = dir.path().join("a.svgz");
        std::fs::write(&svgz, b"\x1f\x8b\x08\x00").unwrap();
        let parts = document_parts(&svgz, false).unwrap();
        assert!(parts
            .body
            .contains("Preview of .svgz files is not implemented yet."));
        assert!(!parts.body.contains("<img"));
    }
}
