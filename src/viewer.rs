//! Turns a file into the HTML shown in the content area (the body of py-md-view's `render_document`).

use crate::documents::{
    classify, cut_note, parse_delimited, read_text, render_delimited, suffix, Kind,
};
use crate::html::escape;
use crate::markdown_render::render_markdown;
use std::path::Path;

/// HTML for `path`, or an error box. Never fails: the page always has something to show.
// shortcut: mermaid diagrams show a notice; they need mermaid.js, next slice.
pub fn render_document(path: &Path, csv_aligned: bool) -> String {
    let kind = classify(path);
    // Paths from the command line skip open_path's is_file check; reading a FIFO would block forever.
    if std::fs::metadata(path).is_ok_and(|m| !m.is_file()) {
        return format!(
            r#"<div class="error">Not a regular file: {}</div>"#,
            escape(&path.display().to_string())
        );
    }
    if kind == Kind::Raster {
        return render_raster(path);
    }
    if kind == Kind::Svg && suffix(path) != ".svgz" {
        return render_svg(path);
    }
    let text = match read_text(path) {
        Ok(t) => t,
        Err(e) => {
            return format!(
                r#"<div class="error">Cannot read {}: {}</div>"#,
                escape(&path.display().to_string()),
                escape(&e.to_string())
            )
        }
    };
    let note = cut_note(path);
    let note = if note.is_empty() {
        String::new()
    } else {
        format!(r#"<div class="csv-info">Showing {}</div>"#, escape(&note))
    };
    let body = match kind {
        Kind::Markdown => render_markdown(&text).0,
        Kind::Csv => {
            let (rows, width, delimiter, truncated) = parse_delimited(&text, &suffix(path));
            render_delimited(&rows, width, delimiter, csv_aligned, truncated)
        }
        // shortcut: .svgz is gzip and needs decompressing first; shown as a notice until a gzip decoder is added.
        Kind::Svg if suffix(path) == ".svgz" => not_implemented(path),
        // Raster and SVG returned above.
        Kind::Svg | Kind::Raster | Kind::Mermaid => not_implemented(path),
        Kind::Text => format!("<pre>{}</pre>", escape(&text)),
    };
    format!("{note}{body}")
}

/// Largest image shown; a data: URL holds the whole file in the page.
const MAX_IMAGE_BYTES: u64 = 64 << 20;

/// MIME type for a raster extension (from `suffix`), as browsers expect it in a data: URL.
fn raster_mime(ext: &str) -> &'static str {
    match ext {
        ".jpg" | ".jpeg" => "image/jpeg",
        ".gif" => "image/gif",
        ".webp" => "image/webp",
        ".bmp" => "image/bmp",
        ".ico" => "image/x-icon",
        ".avif" => "image/avif",
        _ => "image/png", // .png and .apng
    }
}

/// The bytes of an image, at most MAX_IMAGE_BYTES, or the error box to show instead.
fn read_image(path: &Path) -> Result<Vec<u8>, String> {
    use std::io::Read as _;
    let display = escape(&path.display().to_string());
    let mut bytes = Vec::new();
    let read =
        std::fs::File::open(path).and_then(|f| f.take(MAX_IMAGE_BYTES + 1).read_to_end(&mut bytes));
    if let Err(e) = read {
        return Err(format!(
            r#"<div class="error">Cannot read {display}: {}</div>"#,
            escape(&e.to_string())
        ));
    }
    if bytes.len() as u64 > MAX_IMAGE_BYTES {
        return Err(format!(
            r#"<div class="error">Image too large to show: {display}</div>"#
        ));
    }
    Ok(bytes)
}

/// A raster image as an <img> with a data: URL: a page loaded from a string cannot reach file:// URLs.
fn render_raster(path: &Path) -> String {
    use base64::Engine as _;
    match read_image(path) {
        Ok(bytes) => format!(
            r#"<img class="raster" alt="{}" src="data:{};base64,{}">"#,
            escape(&path.display().to_string()),
            raster_mime(&suffix(path)),
            base64::engine::general_purpose::STANDARD.encode(&bytes)
        ),
        Err(error) => error,
    }
}

/// An SVG as an <img>, never inline: its scripts and event handlers must not run in a page that
/// can call the host. The file's own bytes, so its declared encoding (UTF-16 too) still holds.
fn render_svg(path: &Path) -> String {
    match read_image(path) {
        Ok(bytes) => format!(
            r#"<img alt="{}" src="data:image/svg+xml,{}">"#,
            escape(&suffix(path)),
            percent_encode(&bytes)
        ),
        Err(error) => error,
    }
}

fn not_implemented(path: &Path) -> String {
    format!(
        r#"<div class="csv-info">Preview of {} files is not implemented yet.</div>"#,
        escape(&suffix(path))
    )
}

/// Every byte outside `[A-Za-z0-9-._~]` as `%XX`, so the bytes are a valid data: URL.
fn percent_encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len());
    for &b in bytes {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_markdown_text_and_missing_file() {
        let dir = tempfile::tempdir().unwrap();
        let md = dir.path().join("a.md");
        std::fs::write(&md, "# Title\n").unwrap();
        assert!(render_document(&md, false).contains("<h1"));
        let txt = dir.path().join("a.txt");
        std::fs::write(&txt, "<b>x</b>").unwrap();
        assert!(render_document(&txt, false).contains("&lt;b&gt;"));
        assert!(render_document(&dir.path().join("none.md"), false).contains("Cannot read"));
        let svg = dir.path().join("a.svg");
        std::fs::write(&svg, r#"<svg onload="x()"></svg>"#).unwrap();
        let html = render_document(&svg, false);
        assert!(html.starts_with("<img") && !html.contains("<svg"));
    }

    #[test]
    fn raster_images_become_data_urls() {
        let dir = tempfile::tempdir().unwrap();
        let jpg = dir.path().join("a.JPG");
        std::fs::write(&jpg, [0xFF, 0xD8, 0xFF]).unwrap();
        let html = render_document(&jpg, false);
        assert!(
            html.contains(r#"src="data:image/jpeg;base64,/9j/""#),
            "{html}"
        );
        assert!(render_document(&dir.path().join("none.png"), false).contains("Cannot read"));
    }

    #[test]
    fn utf16_svg_keeps_its_original_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let svg = dir.path().join("u.svg");
        let mut bytes = vec![0xFF, 0xFE];
        bytes.extend(
            r#"<?xml version="1.0" encoding="UTF-16"?><svg/>"#
                .encode_utf16()
                .flat_map(u16::to_le_bytes),
        );
        std::fs::write(&svg, bytes).unwrap();
        let html = render_document(&svg, false);
        assert!(
            html.contains(r#"src="data:image/svg+xml,%FF%FE%3C%00"#),
            "{html}"
        );
    }

    #[test]
    fn directory_named_like_a_document_is_not_read() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path().join("d.md");
        std::fs::create_dir(&d).unwrap();
        assert!(render_document(&d, false).contains("Not a regular file"));
    }

    #[test]
    fn svgz_shows_a_notice_not_a_broken_image() {
        let dir = tempfile::tempdir().unwrap();
        let svgz = dir.path().join("a.svgz");
        std::fs::write(&svgz, b"\x1f\x8b\x08\x00").unwrap();
        let html = render_document(&svgz, false);
        assert!(html.contains("Preview of .svgz files is not implemented yet."));
        assert!(!html.contains("<img"));
    }
}
