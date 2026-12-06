//! T2.9: what happens to an image `src` in a Markdown document. The page's `<base href>` is
//! the document folder's protocol URL; the webview resolves `src` against it (the resolved
//! URLs below are written out by the URL standard's rules), and the protocol serves the file
//! only under the folder of an open document. py-md-view used `file:` URLs instead.

use md_view::markdown_render::render_markdown;
use md_view::security::{csp, file_url, path_from_request, served_file_in, Refusal, ORIGIN};
use std::path::PathBuf;

/// The `src` the Markdown image `![x](<dest>)` is written with.
fn rendered_src(dest: &str) -> String {
    let body = render_markdown(&format!("![x]({dest})\n"));
    let start = body.find("src=\"").map(|i| i + 5).unwrap();
    let end = body[start..].find('"').unwrap() + start;
    body[start..end].to_string()
}

/// What the protocol answers for a URL the webview asks it for.
fn served(url: &str, roots: &[PathBuf]) -> Result<PathBuf, Refusal> {
    let rest = url.strip_prefix(ORIGIN).expect("one of our URLs");
    let path = rest.split(['#', '?']).next().unwrap_or_default();
    let requested = path_from_request(path).ok_or(Refusal::NotFound)?;
    served_file_in(&requested, roots).map(|(real, _)| real)
}

#[test]
fn image_sources_resolve_and_are_served_or_refused() {
    let tmp = tempfile::tempdir().unwrap();
    let top = dunce::canonicalize(tmp.path()).unwrap();
    let dir = top.join("doc");
    std::fs::create_dir_all(dir.join("sub")).unwrap();
    for name in [
        "pic.png",
        "sub/pic.png",
        "my pic.png",
        "a#b.png",
        "100%.png",
    ] {
        std::fs::write(dir.join(name), b"PNG").unwrap();
    }
    std::fs::write(top.join("out.png"), b"PNG").unwrap();
    let base = format!("{}/", file_url(&dir));
    let parent = format!("{}/", file_url(&top));
    let roots = [dir.clone()];
    let ok = |name: &str| Ok(dir.join(name));

    // (Markdown destination, src as rendered, URL the webview requests, answer)
    let cases: Vec<(&str, &str, String, Result<PathBuf, Refusal>)> = vec![
        (
            "pic.png",
            "pic.png",
            format!("{base}pic.png"),
            ok("pic.png"),
        ),
        (
            "./pic.png",
            "./pic.png",
            format!("{base}pic.png"),
            ok("pic.png"),
        ),
        (
            "sub/pic.png",
            "sub/pic.png",
            format!("{base}sub/pic.png"),
            ok("sub/pic.png"),
        ),
        (
            "sub/../pic.png",
            "sub/../pic.png",
            format!("{base}pic.png"),
            ok("pic.png"),
        ),
        (
            "my%20pic.png",
            "my%20pic.png",
            format!("{base}my%20pic.png"),
            ok("my pic.png"),
        ),
        (
            "<my pic.png>",
            "my%20pic.png",
            format!("{base}my%20pic.png"),
            ok("my pic.png"),
        ),
        (
            "a%23b.png",
            "a%23b.png",
            format!("{base}a%23b.png"),
            ok("a#b.png"),
        ),
        // A raw `#` starts the fragment, in Python's file: URLs too.
        (
            "a#b.png",
            "a#b.png",
            format!("{base}a#b.png"),
            Err(Refusal::NotFound),
        ),
        (
            "100%25.png",
            "100%25.png",
            format!("{base}100%25.png"),
            ok("100%.png"),
        ),
        (
            "pic.png?v=2",
            "pic.png?v=2",
            format!("{base}pic.png?v=2"),
            ok("pic.png"),
        ),
        // Outside the open document's folder: refused (py-md-view's file: page showed it).
        (
            "../out.png",
            "../out.png",
            format!("{parent}out.png"),
            Err(Refusal::Forbidden),
        ),
        // Root-relative: not a /file/ URL (py-md-view read the drive's root).
        (
            "/pic.png",
            "/pic.png",
            format!("{ORIGIN}/pic.png"),
            Err(Refusal::NotFound),
        ),
    ];
    for (dest, src, url, answer) in cases {
        assert_eq!(rendered_src(dest), src, "src of {dest:?}");
        assert_eq!(served(&url, &roots), answer, "{dest:?} requested as {url}");
    }

    // Markdown reads `\\` as one escaped backslash, written percent-encoded: a file name in
    // the folder, never a network path.
    assert_eq!(
        rendered_src(r"\\host\share\x.png"),
        "%5Chost%5Cshare%5Cx.png"
    );
    let url = format!("{base}%5Chost%5Cshare%5Cx.png");
    assert_eq!(served(&url, &roots), Err(Refusal::NotFound));

    // Never sent to the protocol: other schemes, and network spellings. `//host/x` (and a raw
    // HTML `\\host\x`) resolve to `http://host/x` here, which img-src does not allow, so no
    // sign-in reaches another host (py-md-view's file: page made that a UNC read).
    assert_eq!(rendered_src("C:/x.png"), "C:/x.png");
    assert_eq!(rendered_src("//host/share/x.png"), "//host/share/x.png");
    assert_eq!(
        rendered_src("data:image/png;base64,AA=="),
        "data:image/png;base64,AA=="
    );
    assert_eq!(
        rendered_src("https://example.org/x.png"),
        "https://example.org/x.png"
    );
    let policy = csp(None);
    let img_src = policy
        .split(';')
        .find_map(|d| d.trim().strip_prefix("img-src "))
        .unwrap();
    let sources: Vec<&str> = img_src.split_whitespace().collect();
    assert!(
        !sources.contains(&"http:") && !sources.contains(&"*"),
        "{img_src}"
    );
    assert!(
        sources.contains(&"data:") && sources.contains(&"https:"),
        "{img_src}"
    );
    // A network path inside a local document folder's URL space is refused too.
    let unc = format!("{ORIGIN}/file///host/share/x.png");
    assert_eq!(served(&unc, &roots), Err(Refusal::Forbidden));
}
