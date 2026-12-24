//! Read-only security policy: the page's CSP and the `mdview` custom protocol (T1.4).
//!
//! The protocol serves two things: the page itself (`/page/<n>`) and files under the folder of
//! any open document (`/file/<path>`); the page's `<base href>` points at the active one's, so
//! that relative images in a document load. py-md-view used `file://` URLs for both.

use crate::links::{is_network_path, path_from_href, percent_decode_bytes, resolve, MAX_HREF_LEN};
use std::fs::File;
use std::io::Read as _;
use std::path::{Component, Path, PathBuf};

/// The custom protocol's name, as registered with wry.
pub const SCHEME: &str = "mdview";

/// Where the page lives. WebView2 has no custom schemes: wry serves them as `http://<scheme>.<host>`.
pub const ORIGIN: &str = if cfg!(windows) {
    "http://mdview.localhost"
} else {
    "mdview://localhost"
};

/// Where the protocol serves the verified local mermaid.min.js (page.py used its `file:` URL).
pub const MERMAID_PATH: &str = "/asset/mermaid.min.js";

const PAGE_PREFIX: &str = "/page/";
const FILE_PREFIX: &str = "/file/";

/// Largest file served: an image document is read whole into one response.
pub const MAX_SERVED_BYTES: u64 = 64 << 20;

/// The page's Content-Security-Policy, as page.py sets it, plus our protocol's origin where
/// page.py allows `file:` (the page's images and styles now come from there). Only scripts
/// carrying this page's nonce run: a document's own `<script>` or `onerror=` would otherwise
/// reach the host API. Without a nonce no script runs at all: a fixed one would be a nonce a
/// document could copy.
///
/// `base-uri` is ours, not page.py's, and is defence in depth: HTML uses the first `<base>`,
/// which is the page's own, so a document's `<base>` in the body is already ignored; this
/// keeps it so if a page ever has none. `'none'` would refuse the page's own `<base>` too.
pub fn csp(nonce: Option<&str>) -> String {
    let scripts = nonce.map_or_else(|| "'none'".to_string(), |n| format!("'nonce-{n}'"));
    format!(
        "default-src 'self' file: data: blob: https:; script-src {scripts}; \
         style-src 'unsafe-inline' file: {ORIGIN}; img-src file: data: blob: https: {ORIGIN}; \
         object-src 'none'; frame-src 'none'; form-action 'none'; base-uri {ORIGIN};"
    )
}

/// The URL of page number `n`, with the bridge key in the fragment (see `bridge.rs`).
pub fn page_url(n: u64, key: &str) -> String {
    format!("{ORIGIN}{PAGE_PREFIX}{n}#{key}")
}

/// The page number a request path asks for (`/page/<n>`).
pub fn page_number(request_path: &str) -> Option<u64> {
    request_path.strip_prefix(PAGE_PREFIX)?.parse().ok()
}

/// Whether the webview may navigate to `url`: one of our pages, nothing else. Links never
/// navigate (the viewer script cancels them), so anything else is a document trying to leave.
pub fn is_our_page(url: &str) -> bool {
    url.strip_prefix(ORIGIN)
        .and_then(|rest| rest.strip_prefix(PAGE_PREFIX))
        .is_some_and(|rest| {
            let n = rest.split(['#', '?']).next().unwrap_or_default();
            !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())
        })
}

/// The protocol URL that serves `path` (absolute). Bytes outside `[A-Za-z0-9-._~/:]` are
/// percent-encoded, so `#`, `?` and `%` in a file name stay part of the path. Raw OS bytes are
/// used, so non-UTF-8 file names round-trip through the protocol unchanged.
pub fn file_url(path: &Path) -> String {
    let bytes = path.as_os_str().as_encoded_bytes();
    let text = if cfg!(windows) {
        bytes
            .iter()
            .copied()
            .map(|b| if b == b'\\' { b'/' } else { b })
            .collect::<Vec<u8>>()
    } else {
        bytes.to_vec()
    };
    let mut out = format!("{ORIGIN}{FILE_PREFIX}");
    for &b in text.iter() {
        if b.is_ascii_alphanumeric() || b"-._~/:".contains(&b) {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// The local path a `/file/…` request path names, decoded; `None` for any other path. Raw bytes
/// are preserved, so non-Unicode file names round-trip unchanged; bytes that cannot be a path
/// here (NUL, malformed on Windows) give `None`.
pub fn path_from_request(request_path: &str) -> Option<PathBuf> {
    let bytes = percent_decode_bytes(request_path.strip_prefix(FILE_PREFIX)?);
    if bytes.contains(&0) {
        return None;
    }
    native_path(bytes)
}

#[cfg(not(windows))]
fn native_path(mut bytes: Vec<u8>) -> Option<PathBuf> {
    use std::os::unix::ffi::OsStringExt as _;
    // `file_url` keeps an absolute path's own "/": adding another would give "//tmp/…",
    // which `is_under` (a string compare) never matches against the root.
    if !bytes.starts_with(b"/") {
        bytes.insert(0, b'/');
    }
    Some(std::ffi::OsString::from_vec(bytes).into())
}

/// Decodes what `file_url` writes: UTF-8, plus an unpaired surrogate as its three-byte form.
/// Anything else is refused, overlong spellings of a separator or `.` included.
#[cfg(windows)]
fn native_path(bytes: Vec<u8>) -> Option<PathBuf> {
    use std::os::windows::ffi::OsStringExt as _;
    let mut wide = Vec::with_capacity(bytes.len());
    let mut rest = bytes.as_slice();
    while let Some(chunk) = rest.utf8_chunks().next() {
        wide.extend(chunk.valid().replace('/', "\\").encode_utf16());
        rest = match rest.get(chunk.valid().len()..)? {
            [] => break,
            [0xED, hi @ 0xA0..=0xBF, lo @ 0x80..=0xBF, tail @ ..] => {
                wide.push(0xD000 | u16::from(hi & 0x3F) << 6 | u16::from(lo & 0x3F));
                tail
            }
            _ => return None,
        };
    }
    Some(std::ffi::OsString::from_wide(&wide).into())
}

/// A link target from the page as a local path. The viewer script hands over `a.href`, which
/// `<base href>` resolved to one of our `/file/` URLs; anything else goes to `path_from_href`.
pub fn local_path_from_href(href: &str, base: &Path) -> Option<PathBuf> {
    let trimmed = href.trim();
    let Some(rest) = trimmed.strip_prefix(ORIGIN) else {
        return path_from_href(trimmed, base);
    };
    if rest.len() > MAX_HREF_LEN {
        return None;
    }
    let path = path_from_request(rest.split(['#', '?']).next().unwrap_or_default())?;
    // Left as written, so the caller can ask before this PC signs in to another host.
    if is_network_path(&path) {
        return Some(path);
    }
    resolve(&path)
}

/// Why a file is not served, as an HTTP status.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// Outside the served folder, on the network, or not a regular file.
    Forbidden,
    NotFound,
    TooLarge,
}

impl Refusal {
    pub fn status(self) -> u16 {
        match self {
            Refusal::Forbidden => 403,
            Refusal::NotFound => 404,
            Refusal::TooLarge => 413,
        }
    }
}

/// The real path of `requested`, opened, when it may be served: under the real `root` as
/// written and with no `..`, still under it once its links are followed (so a symlink out of
/// it is refused), and a regular file.
///
/// A network path is served only under a `root` on the network, which is the folder of a
/// document the reader opened there (a mapped drive canonicalises to `\\server\share`), so
/// that share is already signed in to. Anywhere else it is refused from the text alone,
/// before anything touches the file system, so no sign-in is sent. Under a local root, links
/// are followed by `resolve`, one hop at a time, so a link to a share is refused before
/// anything touches the share. Under a share root, though, the OS follows links while
/// canonicalising, so a link there to another computer is contacted before the containment
/// check refuses it. The file type is checked again on the handle, so a file swapped in
/// after the path checks is not what gets read.
// shortcut: a folder swapped for a link between `resolve` and the open is still followed;
// closing that needs a root-confined open (openat with O_NOFOLLOW per component), not in std.
// shortcut: links on an opened share are followed by the OS, other hosts included; upgrade to
// reading them hop by hop, as `resolve` does locally, if shares with such links matter.
pub fn served_file(requested: &Path, root: &Path) -> Result<(PathBuf, File), Refusal> {
    let on_share = is_network_path(root);
    if is_network_path(requested) != on_share {
        return Err(Refusal::Forbidden);
    }
    let root = if on_share {
        root.to_path_buf()
    } else {
        resolve(root)
            .filter(|r| !is_network_path(r))
            .ok_or(Refusal::Forbidden)?
    };
    // Checked as written first, so a request cannot even learn whether a file outside exists.
    // Case-insensitive on Windows, as its volumes are; `real` below is checked exactly.
    if !crate::sidebar::is_under(requested, &root)
        || requested
            .components()
            .any(|c| matches!(c, Component::ParentDir))
    {
        return Err(Refusal::Forbidden);
    }
    let (root, real) = if on_share {
        // `resolve` leaves share paths alone: the OS follows their links here, and both sides
        // come back in one spelling, so a link out of the opened folder fails the check below.
        let root = dunce::canonicalize(&root).map_err(|_| Refusal::Forbidden)?;
        (
            root,
            dunce::canonicalize(requested).map_err(|_| Refusal::NotFound)?,
        )
    } else {
        let real = resolve(requested).ok_or(Refusal::NotFound)?;
        if is_network_path(&real) {
            return Err(Refusal::Forbidden);
        }
        (root, real)
    };
    if !real.starts_with(&root) {
        return Err(Refusal::Forbidden);
    }
    let regular = |meta: std::io::Result<std::fs::Metadata>| match meta {
        Ok(meta) if meta.is_file() => Ok(()),
        Ok(_) => Err(Refusal::Forbidden),
        Err(_) => Err(Refusal::NotFound),
    };
    // Before the open too: opening a FIFO waits for a writer.
    regular(std::fs::symlink_metadata(&real))?;
    let file = File::open(&real).map_err(|_| Refusal::NotFound)?;
    // real could have been swapped for a link between resolve and open: refuse it now so a link
    // out of root is never read. After this, only a swap after this check slips through; closing
    // that needs a root-confined open (openat with O_NOFOLLOW per component), not in std.
    // shortcut: a folder swapped for a link between the final stat and read_capped is still followed;
    // closing that needs a root-confined open too.
    regular(std::fs::symlink_metadata(&real))?;
    let meta = file.metadata().map_err(|_| Refusal::NotFound)?;
    if !meta.is_file() {
        return Err(Refusal::Forbidden);
    }
    Ok((real, file))
}

/// `served_file` under the first of `roots` that serves `requested`. When none does, a refusal
/// from a root the path is under (missing, not a regular file) beats a plain `Forbidden`.
pub fn served_file_in(requested: &Path, roots: &[PathBuf]) -> Result<(PathBuf, File), Refusal> {
    let mut refusal = Refusal::Forbidden;
    for root in roots {
        match served_file(requested, root) {
            Ok(found) => return Ok(found),
            Err(Refusal::Forbidden) => {}
            Err(r) => refusal = r,
        }
    }
    Err(refusal)
}

/// The bytes of a served file, at most `cap`: a larger one is refused before anything is
/// read, and the read itself stops at the cap, so a file that grows after the check cannot
/// make the response unbounded.
pub fn read_capped(file: File, cap: u64) -> Result<Vec<u8>, Refusal> {
    if file.metadata().map_err(|_| Refusal::NotFound)?.len() > cap {
        return Err(Refusal::TooLarge);
    }
    let mut bytes = Vec::new();
    file.take(cap.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|_| Refusal::NotFound)?;
    if bytes.len() as u64 > cap {
        return Err(Refusal::TooLarge);
    }
    Ok(bytes)
}

/// The bytes the protocol sends for a served file: the file, at most `cap`, and a `.svgz` is
/// gzip inflated to at most `cap` too, so a small bomb cannot make the response unbounded.
/// The engine inflated it itself when py-md-view loaded it from a `file:` URL.
pub fn read_served(path: &Path, file: File, cap: u64) -> Result<Vec<u8>, Refusal> {
    let bytes = read_capped(file, cap)?;
    if crate::documents::suffix(path) != ".svgz" {
        return Ok(bytes);
    }
    let mut svg = Vec::new();
    flate2::read::MultiGzDecoder::new(bytes.as_slice())
        .take(cap.saturating_add(1))
        .read_to_end(&mut svg)
        .map_err(|_| Refusal::NotFound)?;
    if svg.len() as u64 > cap {
        return Err(Refusal::TooLarge);
    }
    Ok(svg)
}

/// The Content-Type for a served file, by extension; unknown types are opaque bytes.
pub fn content_type(path: &Path) -> &'static str {
    match crate::documents::suffix(path).as_str() {
        ".png" | ".apng" => "image/png",
        ".jpg" | ".jpeg" => "image/jpeg",
        ".gif" => "image/gif",
        ".webp" => "image/webp",
        ".bmp" => "image/bmp",
        ".ico" => "image/x-icon",
        ".avif" => "image/avif",
        ".svg" | ".svgz" => "image/svg+xml",
        ".css" => "text/css; charset=utf-8",
        _ => "application/octet-stream",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn csp_is_page_py_plus_our_origin() {
        assert_eq!(
            csp(Some("N")),
            format!(
                "default-src 'self' file: data: blob: https:; script-src 'nonce-N'; \
                 style-src 'unsafe-inline' file: {ORIGIN}; img-src file: data: blob: https: {ORIGIN}; \
                 object-src 'none'; frame-src 'none'; form-action 'none'; base-uri {ORIGIN};"
            )
        );
        assert!(!csp(Some("N")).contains("unsafe-eval"));
    }

    /// The sources a directive allows. A missing directive fails the test: CSP has no
    /// `default-src` fallback for `base-uri` or `form-action`, so none is taken for any.
    fn directive(policy: &str, name: &str) -> Vec<String> {
        let find = |name: &str| {
            policy
                .split(';')
                .map(str::trim)
                .find_map(|d| d.strip_prefix(name)?.strip_prefix(' '))
                .map(|s| s.split_whitespace().map(String::from).collect::<Vec<_>>())
        };
        find(name).unwrap_or_else(|| panic!("no {name} directive in {policy}"))
    }

    #[test]
    #[should_panic(expected = "no base-uri directive")]
    fn directive_does_not_take_default_src_for_base_uri() {
        directive("default-src 'self'; form-action 'none';", "base-uri");
    }

    #[test]
    #[should_panic(expected = "no form-action directive")]
    fn directive_does_not_take_default_src_for_form_action() {
        directive("default-src 'self'; base-uri 'self';", "form-action");
    }

    /// An unclosed `<script>` in the body creates no script element, and in the whole page the
    /// first script is still the page's own nonced `window.__MDV__` initialiser.
    fn assert_unclosed_script_is_inert(snippet: &str, body: &str) {
        assert!(
            !body.to_ascii_lowercase().contains("<script"),
            "{snippet}: {body}"
        );
        let sidebar = crate::page::Sidebar::default();
        let view = crate::page::View {
            style: "light",
            font: "system",
            zoom: 1.0,
            fit: false,
            scroll: 0.0,
            can_go_back: false,
            tabs: &[],
            active_tab: 0,
            sidebar: &sidebar,
            csv_align: false,
            find_query: "",
        };
        let parts = crate::viewer::DocParts {
            body: body.to_string(),
            mode: "doc",
            subtitle: String::new(),
            base: None,
            vector: false,
            view_box: None,
            csv: false,
            with_mermaid: false,
        };
        let page = crate::page::build_page(&parts, "t", &view);
        let nonce = page
            .split("'nonce-")
            .nth(1)
            .and_then(|rest| rest.split('\'').next())
            .unwrap_or_else(|| panic!("{snippet}: no nonce in the page"));
        let init = format!(r#"<script nonce="{nonce}">window.__MDV__ = {{"#);
        let first = page.to_ascii_lowercase().find("<script");
        assert_eq!(first, page.find(&init), "{snippet}: {body}");
        // The body sits before the initialiser and holds no script of its own.
        let content = page.find(r#"<div id="content">"#).unwrap_or(usize::MAX);
        assert!(first.is_some_and(|at| content < at), "{snippet}: {body}");
    }

    /// T1.4: each hostile snippet is either removed or made inert by the sanitiser, or blocked by
    /// the CSP. py-md-view relies on the same CSP plus its meta and `name=` rewrites.
    #[test]
    fn hostile_document_html_is_neutralised() {
        let policy = csp(Some("N"));
        let scripts = directive(&policy, "script-src");
        // Inline handlers, `javascript:` URLs, unnonced and remote scripts: only the nonce runs.
        assert_eq!(scripts, ["'nonce-N'"]);
        let render = crate::markdown_render::render_markdown;
        for snippet in [
            r#"<img src=x onerror="evil()">"#,
            r#"<a href="javascript:evil()">x</a>"#,
            r#"<svg onload="evil()"><circle r="1"/></svg>"#,
            r#"<div onclick="evil()" onmouseover=evil()>x</div>"#,
        ] {
            // Left in the page as py-md-view leaves it (the CSP stops it), or removed (T1.4).
            let html = render(snippet);
            assert!(
                html.contains(snippet)
                    || (!html.contains("evil()") && !html.contains("example.com")),
                "{snippet}: {html}"
            );
        }
        // An unclosed <script> is escaped: left open, it would swallow the page's configuration script.
        let html = render(r#"<script src="https://example.com/x.js">"#);
        assert!(!html.contains("<script"), "{html}");
        assert!(html.contains("&lt;script"), "{html}");
        for snippet in [
            r#"<script src="https://example.com/x.js">"#,
            "<script>evil()",
            "<SCRIPT\ntype=module>evil()",
            "text\n\n<script>evil()\n\nmore",
        ] {
            assert_unclosed_script_is_inert(snippet, &render(snippet));
        }
        // A closed <script>, also inside SVG, is removed outright.
        for snippet in [
            "<script>evil()</script>",
            "<SCRIPT type=module>\nevil()\n</SCRIPT>",
            "<svg><script>evil()</script></svg>",
        ] {
            let html = render(snippet);
            assert!(!html.contains("evil"), "{snippet}: {html}");
        }
        // <meta http-equiv>: CSP cannot stop a refresh, so the pragma is emptied (first copy wins).
        let html = render(r#"<meta http-equiv="refresh" content="0;url=https://example.com">"#);
        assert!(
            html.contains(r#"<meta http-equiv="" http-equiv="refresh""#),
            "{html}"
        );
        let html = render("<div>\n<META/HTTP-EQUIV=refresh content=0>\n</div>");
        assert!(html.contains(r#"<meta http-equiv=""/HTTP-EQUIV"#), "{html}");
        // Plugins, frames and form posts are refused outright.
        assert_eq!(directive(&policy, "object-src"), ["'none'"]);
        assert_eq!(directive(&policy, "frame-src"), ["'none'"]);
        assert_eq!(directive(&policy, "form-action"), ["'none'"]);
        // <base>: only one of ours (the page's own comes first anyway, see page.rs).
        assert_eq!(directive(&policy, "base-uri"), [ORIGIN]);
        // Named <img>/<form>/<embed>/<iframe>/<object> cannot replace document methods.
        for tag in ["img", "form", "embed", "iframe", "object"] {
            let html = render(&format!(r#"<{tag} name="getElementById">"#));
            assert!(html.contains("data-mdv-name="), "{tag}: {html}");
        }
        assert!(render(r#"<object id="body">"#).contains("data-mdv-id="));
        // Styles: inline only; a remote stylesheet is refused. `url()` in a style loads as an
        // image, which, as in page.py, may come from https: (a remote picture, never a script).
        let styles = directive(&policy, "style-src");
        assert!(
            !styles.iter().any(|s| s == "https:" || s == "*"),
            "{styles:?}"
        );
        assert!(directive(&policy, "img-src").contains(&"https:".to_string()));
        // Navigation away from our pages is refused by the webview host.
        assert!(!is_our_page("javascript:evil()"));
        // Legitimate README HTML passes through unchanged.
        for snippet in [
            r#"<p align="center"><img src="logo.png" width="120" alt="logo"></p>"#,
            "<details><summary>More</summary>\n\nText\n\n</details>",
            "<kbd>Ctrl</kbd>+<kbd>C</kbd><br><sup>1</sup>",
            r#"<svg width="10" height="10"><rect width="10" height="10"/></svg>"#,
            "<table><tr><td>x</td></tr></table>",
        ] {
            let html = render(snippet);
            let first = snippet.lines().next().unwrap();
            assert!(html.contains(first), "{snippet}: {html}");
        }
    }

    #[test]
    fn without_a_nonce_no_script_runs() {
        let policy = csp(None);
        assert!(policy.contains("script-src 'none';"), "{policy}");
        assert!(!policy.contains("nonce-"));
    }

    #[test]
    fn only_our_pages_are_navigable() {
        assert!(is_our_page(&page_url(3, "k")));
        assert!(is_our_page(&format!("{ORIGIN}/page/12")));
        for url in [
            format!("{ORIGIN}/file/C:/x.md"),
            format!("{ORIGIN}/page/"),
            format!("{ORIGIN}/page/1x"),
            format!("{ORIGIN}.evil.com/page/1"),
            "https://example.com/page/1".to_string(),
            "about:blank".to_string(),
            "data:text/html,x".to_string(),
        ] {
            assert!(!is_our_page(&url), "{url}");
        }
        assert_eq!(page_number("/page/7"), Some(7));
        assert_eq!(page_number("/page/x"), None);
        assert_eq!(page_number("/file/7"), None);
    }

    #[test]
    fn file_urls_round_trip_with_odd_names() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a b#?%é.png");
        let url = file_url(&path);
        assert!(url.starts_with(&format!("{ORIGIN}/file/")));
        assert!(
            !url[ORIGIN.len()..].contains(['#', '?', ' ', '\\']),
            "{url}"
        );
        let request = &url[ORIGIN.len()..];
        // Compared as text: `PathBuf` equality would hide a doubled leading "/".
        assert_eq!(
            path_from_request(request).map(PathBuf::into_os_string),
            Some(path.into_os_string())
        );
        assert_eq!(path_from_request("/page/1"), None);
        assert_eq!(path_from_request("/file/a%00b"), None);
    }

    #[cfg(windows)]
    #[test]
    fn file_urls_round_trip_names_that_are_not_unicode() {
        use std::os::windows::ffi::{OsStrExt as _, OsStringExt as _};
        // Unpaired surrogates (first, last, reversed pair) next to ordinary and paired characters.
        let name = [
            0xd800, 0x61, 0xe9, 0xdfff, 0xdbff, 0x5c, 0xd83d, 0xde00, 0xdc00,
        ];
        let path = Path::new(r"C:\docs").join(std::ffi::OsString::from_wide(&name));
        let back = path_from_request(&file_url(&path)[ORIGIN.len()..]).unwrap();
        assert!(back
            .as_os_str()
            .encode_wide()
            .eq(path.as_os_str().encode_wide()));
        // Not something `file_url` writes: stray, truncated and overlong ("/", ".") bytes.
        for bad in [
            "%FF",
            "%ED%A0",
            "%ED%A0x",
            "%80",
            "%C0%AF",
            "%C0%AE%C0%AE",
            "%F4%90%80%80",
        ] {
            assert_eq!(
                path_from_request(&format!("/file/C:/a{bad}")),
                None,
                "{bad}"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn file_urls_round_trip_names_that_are_not_unicode() {
        use std::os::unix::ffi::OsStringExt as _;
        let path = Path::new("/docs").join(std::ffi::OsString::from_vec(
            b"a\xff\xed\xa0\x80.png".to_vec(),
        ));
        assert_eq!(
            path_from_request(&file_url(&path)[ORIGIN.len()..]).map(PathBuf::into_os_string),
            Some(path.into_os_string())
        );
    }

    #[test]
    fn links_resolved_against_our_base_come_back_as_paths() {
        let dir = tempfile::tempdir().unwrap();
        let real = dunce::canonicalize(dir.path()).unwrap();
        std::fs::write(real.join("b.md"), "x").unwrap();
        let href = format!("{}#part", file_url(&real.join("b.md")));
        assert_eq!(
            local_path_from_href(&href, Path::new("/elsewhere")),
            Some(real.join("b.md"))
        );
        assert_eq!(local_path_from_href("b.md", &real), Some(real.join("b.md")));
        // Decoded once: a name holding "%41" is not read as "A".
        std::fs::write(real.join("a%41.md"), "x").unwrap();
        let href = file_url(&real.join("a%41.md"));
        assert_eq!(
            local_path_from_href(&href, &real),
            Some(real.join("a%41.md"))
        );
    }

    fn setup() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let root = dunce::canonicalize(dir.path()).unwrap().join("docs");
        std::fs::create_dir_all(root.join("img")).unwrap();
        std::fs::write(root.join("img").join("x.png"), b"PNG").unwrap();
        std::fs::write(dir.path().join("secret.txt"), b"s").unwrap();
        (dir, root)
    }

    #[test]
    fn serves_a_file_under_the_root() {
        let (_dir, root) = setup();
        let file = root.join("img").join("x.png");
        let (real, handle) = served_file(&file, &root).unwrap();
        assert_eq!(real, file);
        assert_eq!(read_capped(handle, 3), Ok(b"PNG".to_vec()));
        assert_eq!(content_type(&file), "image/png");
        assert_eq!(content_type(Path::new("a.SVG")), "image/svg+xml");
        assert_eq!(content_type(Path::new("a.exe")), "application/octet-stream");
        assert_eq!(content_type(Path::new("a.svgz")), "image/svg+xml");
    }

    fn gzip(bytes: &[u8]) -> Vec<u8> {
        use std::io::Write as _;
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::best());
        gz.write_all(bytes).unwrap();
        gz.finish().unwrap()
    }

    #[test]
    fn svgz_is_served_inflated_and_capped() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.SVGZ");
        let svg = b"<svg viewBox='0 0 4 2'></svg>";
        std::fs::write(&file, gzip(svg)).unwrap();
        let open = || File::open(&file).unwrap();
        assert_eq!(read_served(&file, open(), 1 << 20), Ok(svg.to_vec()));
        // Each gzip member is inflated: a declaration in one member and the element in the next.
        let mut members = gzip(b"<?xml version='1.0'?>");
        members.extend(gzip(svg));
        std::fs::write(&file, members).unwrap();
        let joined = b"<?xml version='1.0'?><svg viewBox='0 0 4 2'></svg>";
        assert_eq!(read_served(&file, open(), 1 << 20), Ok(joined.to_vec()));
        // A bomb: 4 MiB of zeros in a few KiB is cut at the cap, not inflated whole.
        std::fs::write(&file, gzip(&vec![0u8; 4 << 20])).unwrap();
        assert!(open().metadata().unwrap().len() < 64 << 10);
        assert_eq!(read_served(&file, open(), 1 << 20), Err(Refusal::TooLarge));
        // Truncated, empty or not gzip at all: refused, never a panic.
        let whole = gzip(svg);
        for bad in [&whole[..whole.len() / 2], b"", b"<svg/>"] {
            std::fs::write(&file, bad).unwrap();
            assert_eq!(read_served(&file, open(), 1 << 20), Err(Refusal::NotFound));
        }
        // Other files pass through untouched, gzip or not.
        let png = dir.path().join("x.png");
        std::fs::write(&png, &whole).unwrap();
        assert_eq!(
            read_served(&png, File::open(&png).unwrap(), 1 << 20),
            Ok(whole)
        );
    }

    #[cfg(windows)]
    #[test]
    fn serves_a_file_whose_path_differs_from_the_root_only_in_case() {
        let (_dir, root) = setup();
        let parent = root.parent().unwrap();
        let file = parent.join("DOCS").join("IMG").join("x.png");
        let (real, _) = served_file(&file, &root).unwrap();
        assert_eq!(real, root.join("img").join("x.png"));
        let outside = parent.join("DOCS").join("..").join("secret.txt");
        assert!(served_file(&outside, &root).is_err());
    }

    #[test]
    fn refuses_traversal_missing_too_large_and_non_regular() {
        let (_dir, root) = setup();
        let served_file = |p: &Path, root: &Path| served_file(p, root).map(|(real, _)| real);
        let escape = root.join("..").join("secret.txt");
        assert_eq!(served_file(&escape, &root), Err(Refusal::Forbidden));
        let outside = root.parent().unwrap().join("secret.txt");
        assert_eq!(served_file(&outside, &root), Err(Refusal::Forbidden));
        assert_eq!(
            served_file(&root.join("none.png"), &root),
            Err(Refusal::NotFound)
        );
        assert_eq!(
            served_file(&root.join("img"), &root),
            Err(Refusal::Forbidden)
        );
        assert_eq!(
            served_file(Path::new("img/x.png"), &root),
            Err(Refusal::Forbidden)
        );
        let file = root.join("img").join("x.png");
        let open = || File::open(&file).unwrap();
        assert_eq!(read_capped(open(), 2), Err(Refusal::TooLarge));
        // Refused on the size the handle reports, before any byte is read.
        std::fs::write(&file, vec![0u8; 4096]).unwrap();
        assert_eq!(read_capped(open(), 4095), Err(Refusal::TooLarge));
        assert_eq!(Refusal::TooLarge.status(), 413);
    }

    #[cfg(windows)]
    #[test]
    fn refuses_network_paths_before_touching_them() {
        let (_dir, root) = setup();
        let served_file = |p: &Path, root: &Path| served_file(p, root).map(|(real, _)| real);
        for p in [
            r"\\zeus\share\x.png",
            r"\\?\UNC\zeus\share\x.png",
            "//zeus/share/x.png",
        ] {
            assert_eq!(
                served_file(Path::new(p), &root),
                Err(Refusal::Forbidden),
                "{p}"
            );
        }
        assert_eq!(
            served_file(&root.join("img").join("x.png"), Path::new(r"\\zeus\share")),
            Err(Refusal::Forbidden)
        );
        assert_eq!(
            path_from_request("/file///zeus/share/x.png").map(|p| is_network_path(&p)),
            Some(true)
        );
    }

    /// A document opened from a mapped drive canonicalises to `\\server\share\…`: its pictures
    /// are served. `\\?\C:\…` takes the same path through the code without a real share.
    #[cfg(windows)]
    #[test]
    fn serves_pictures_under_an_opened_document_on_a_share() {
        let (_dir, root) = setup();
        let served_file = |p: &Path, root: &Path| served_file(p, root).map(|(real, _)| real);
        let share = PathBuf::from(format!(r"\\?\{}", root.display()));
        assert!(is_network_path(&share));
        assert_eq!(
            served_file(&share.join("img").join("x.png"), &share),
            Ok(root.join("img").join("x.png"))
        );
        assert!(served_file_in(
            &share.join("img").join("x.png"),
            std::slice::from_ref(&share)
        )
        .is_ok());
        assert_eq!(
            served_file(&share.join("none.png"), &share),
            Err(Refusal::NotFound)
        );
        assert_eq!(
            served_file(&share.join("img"), &share),
            Err(Refusal::Forbidden)
        );
        // The other checks still hold on a share. Written out: `join("..")` on a verbatim path
        // drops the `..`. It leads back inside, so only the `..` check refuses it.
        let dotdot = PathBuf::from(format!(r"{}\img\..\img\x.png", share.display()));
        assert!(dotdot.components().any(|c| c == Component::ParentDir));
        assert_eq!(served_file(&dotdot, &share), Err(Refusal::Forbidden));
        let outside = share.parent().unwrap().join("secret.txt");
        assert_eq!(served_file(&outside, &share), Err(Refusal::Forbidden));
        // A share path is never served from a local root, nor a local path from a share root.
        assert_eq!(
            served_file(&share.join("img").join("x.png"), &root),
            Err(Refusal::Forbidden)
        );
        assert_eq!(
            served_file(&root.join("img").join("x.png"), &share),
            Err(Refusal::Forbidden)
        );
        // A link out of the opened folder is refused once the OS has followed it.
        let link = root.join("out.txt");
        if std::os::windows::fs::symlink_file(root.parent().unwrap().join("secret.txt"), &link)
            .is_err()
        {
            eprintln!("symlink not permitted here; skipped");
            return;
        }
        assert_eq!(
            served_file(&share.join("out.txt"), &share),
            Err(Refusal::Forbidden)
        );
    }

    /// Refused from the text alone: nothing here may touch zeus or hermes.
    #[cfg(windows)]
    #[test]
    fn refuses_share_paths_outside_the_opened_folder_without_touching_them() {
        let served_file = |p: &str| {
            served_file(Path::new(p), Path::new(r"\\zeus\share\docs")).map(|(real, _)| real)
        };
        for p in [
            r"\\zeus\share\secret.png",
            r"\\zeus\share\docs\..\secret.png",
            r"\\hermes\share\docs\x.png",
            r"\\zeus\share\docsx\x.png",
        ] {
            assert_eq!(served_file(p), Err(Refusal::Forbidden), "{p}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn refuses_a_symlink_out_of_the_root() {
        let (_dir, root) = setup();
        let served_file = |p: &Path, root: &Path| served_file(p, root).map(|(real, _)| real);
        let link = root.join("out.txt");
        std::os::unix::fs::symlink(root.parent().unwrap().join("secret.txt"), &link).unwrap();
        assert_eq!(served_file(&link, &root), Err(Refusal::Forbidden));
    }

    #[cfg(windows)]
    #[test]
    fn refuses_a_symlink_out_of_the_root() {
        let (_dir, root) = setup();
        let served_file = |p: &Path, root: &Path| served_file(p, root).map(|(real, _)| real);
        let link = root.join("out.txt");
        let target = root.parent().unwrap().join("secret.txt");
        // Creating a symlink needs developer mode or admin on Windows; skip when refused.
        if std::os::windows::fs::symlink_file(&target, &link).is_err() {
            eprintln!("symlink not permitted here; skipped");
            return;
        }
        assert_eq!(served_file(&link, &root), Err(Refusal::Forbidden));
    }

    #[cfg(windows)]
    #[test]
    fn refuses_a_link_to_a_share_without_following_it() {
        let (_dir, root) = setup();
        let served_file = |p: &Path, root: &Path| served_file(p, root).map(|(real, _)| real);
        let link = root.join("net.png");
        // Followed by the OS (canonicalize), this would sign in to zeus, then fail as NotFound.
        if std::os::windows::fs::symlink_file(r"\\zeus\share\x.png", &link).is_err() {
            eprintln!("symlink not permitted here; skipped");
            return;
        }
        assert_eq!(served_file(&link, &root), Err(Refusal::Forbidden));
    }
}
