//! HTML assembly (port of page.py): the page shell with its CSP and nonce, toolbar, tabs,
//! sidebar, find bar, and the page per document. The stylesheet and the viewer script are
//! py-md-view's, embedded unchanged (`assets/viewer.css` = `styles.BASE_CSS`,
//! `assets/viewer.js` = `viewer_js.VIEWER_JS`); like page.py, nothing is substituted into them.
//! The page is rebuilt on every navigation, as py-md-view's `_paint` does.

use std::path::Path;
use std::sync::LazyLock;

use serde::Serialize;
use serde_json::{json, Map, Value};
use syntect::highlighting::ThemeSet;
use syntect::html::css_for_theme_with_class_style;

use crate::config::MERMAID_CDN;
use crate::config::{font_label, style_label, APP_NAME, FONTS, STYLES, ZOOM_STEPS};
use crate::html::escape;
use crate::markdown_render::CLASS_STYLE;
use crate::security::{csp, file_url, MERMAID_PATH, ORIGIN};
use crate::sidebar::{DocNode, FsNode};
use crate::viewer::DocParts;

/// styles.py's BASE_CSS.
pub const VIEWER_CSS: &str = include_str!("../assets/viewer.css");
/// viewer_js.py's VIEWER_JS.
pub const VIEWER_JS: &str = include_str!("../assets/viewer.js");

const ICON_BACK: &str = r#"<svg viewBox="0 0 24 24"><path d="M15 18l-6-6 6-6"/></svg>"#;
const ICON_MINUS: &str = r#"<svg viewBox="0 0 24 24"><path d="M5 12h14"/></svg>"#;
const ICON_PLUS: &str = r#"<svg viewBox="0 0 24 24"><path d="M12 5v14M5 12h14"/></svg>"#;
const ICON_FIT: &str = concat!(
    r#"<svg viewBox="0 0 24 24"><path d="M4 9V5a1 1 0 011-1h4M20 9V5a1 1 0 00-1-1h-4"#,
    r#"M4 15v4a1 1 0 001 1h4M20 15v4a1 1 0 01-1 1h-4"/></svg>"#
);
const ICON_STYLE: &str = concat!(
    r#"<svg viewBox="0 0 24 24"><circle cx="12" cy="12" r="9"/>"#,
    r#"<path d="M12 3a9 9 0 000 18z" fill="currentColor" stroke="none"/></svg>"#
);
const ICON_RELOAD: &str =
    r#"<svg viewBox="0 0 24 24"><path d="M21 12a9 9 0 11-2.6-6.4M21 3v5h-5"/></svg>"#;
const ICON_OPEN: &str = r#"<svg viewBox="0 0 24 24"><path d="M3 7a2 2 0 012-2h4l2 2h7a2 2 0 012 2v8a2 2 0 01-2 2H5a2 2 0 01-2-2z"/></svg>"#;
const ICON_PANEL: &str = concat!(
    r#"<svg viewBox="0 0 24 24"><rect x="3" y="4" width="18" height="16" rx="2"/>"#,
    r#"<path d="M9 4v16"/></svg>"#
);
const ICON_FONT: &str =
    r#"<svg viewBox="0 0 24 24"><path d="M4 19l6-14 6 14M6.5 14h7M16 19h4"/></svg>"#;
const ICON_FIND: &str = concat!(
    r#"<svg viewBox="0 0 24 24"><circle cx="11" cy="11" r="7"/>"#,
    r#"<path d="M20.5 20.5L16.5 16.5"/></svg>"#
);
const ICON_UP: &str = r#"<svg viewBox="0 0 24 24"><path d="M6 15l6-6 6 6"/></svg>"#;
const ICON_DOWN: &str = r#"<svg viewBox="0 0 24 24"><path d="M6 9l6 6 6-6"/></svg>"#;
const ICON_ALIGN: &str = concat!(
    r#"<svg viewBox="0 0 24 24"><path d="M4 6h6M4 12h6M4 18h6"#,
    r#"M14 6h6M14 12h6M14 18h6"/></svg>"#
);

/// A radio-style popup menu; `options` are (value, label).
fn choice_menu_html(
    menu_id: &str,
    kind: &str,
    heading: &str,
    options: &[(&str, &str)],
    active: &str,
    swatches: bool,
    keys: bool,
) -> String {
    let rows: Vec<String> = options
        .iter()
        .enumerate()
        .map(|(i, (value, label))| {
            let checked = if *value == active { "true" } else { "false" };
            let swatch = if swatches {
                format!(r#"<span class="swatch s-{value}"></span>"#)
            } else {
                "<span></span>".to_string()
            };
            let hint = if keys {
                format!(r#"<span class="key">{}</span>"#, i + 1)
            } else {
                "<span></span>".to_string()
            };
            format!(
                r#"    <button type="button" role="menuitemradio" data-value="{value}" aria-checked="{checked}">{swatch}<span>{}</span>{hint}<span class="tick"></span></button>"#,
                escape(label)
            )
        })
        .collect();
    let heading = escape(heading);
    format!(
        "<div class=\"menu\" id=\"{menu_id}\" data-kind=\"{kind}\" role=\"menu\" aria-label=\"{heading}\" hidden>\n    <div class=\"group\">{heading}</div>\n{}\n  </div>",
        rows.join("\n")
    )
}

/// The shell. Both trees are painted by the viewer script from `__MDV__`.
const SIDEBAR_HTML: &str = r#"<div id="sidebar">
  <section class="pane docs" id="paneDocs">
    <header data-pane="docs"><span class="caret">&#9662;</span>
      <span>Open documents</span><span class="count" id="docsCount"></span></header>
    <div class="tree" id="docsTree"></div>
  </section>
  <div id="paneGrip" title="Drag to resize the panels"></div>
  <section class="pane files" id="paneFiles">
    <header data-pane="files"><span class="caret">&#9662;</span>
      <span>Computer</span>
      <button class="reveal" id="revealBtn" type="button"
              title="Reveal the open document">&#9678;</button></header>
    <div class="tree" id="filesTree"></div>
  </section>
</div>
<div id="sideResize" title="Drag to resize"></div>"#;

/// Search UI for the open document. Hidden until asked for.
fn find_bar_html() -> String {
    format!(
        r#"<div id="findbar" role="search" hidden>
  <input id="findInput" type="text" placeholder="Find in document"
         spellcheck="false" autocomplete="off" aria-label="Find in document">
  <span id="findCount" aria-live="polite"></span>
  <button id="findPrev" type="button" title="Previous match (Shift+Enter)"
          disabled>{ICON_UP}</button>
  <button id="findNext" type="button" title="Next match (Enter)"
          disabled>{ICON_DOWN}</button>
  <div class="sep"></div>
  <button id="findClose" type="button" title="Close (Esc)">&times;</button>
</div>"#
    )
}

/// One cell of the tab strip, as page.py's tab dicts.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct TabInfo {
    pub title: String,
    pub path: String,
    pub stale: bool,
}

/// The tab strip.
fn tabs_html(tabs: &[TabInfo], active: usize) -> String {
    let cells: Vec<String> = tabs
        .iter()
        .enumerate()
        .map(|(i, tab)| {
            let selected = if i == active { "true" } else { "false" };
            let title = if tab.title.is_empty() {
                "Untitled"
            } else {
                &tab.title
            };
            let hover = if tab.path.is_empty() {
                title
            } else {
                &tab.path
            };
            format!(
                r#"  <div class="tab" role="tab" data-index="{i}" aria-selected="{selected}" data-stale="{}" title="{}"><span class="dot"></span><span class="label">{}</span><button class="x" type="button" data-close="{i}" title="Close tab (Ctrl+W)">&times;</button></div>"#,
                u8::from(tab.stale),
                escape(hover),
                escape(title)
            )
        })
        .collect();
    format!(
        "<div id=\"tabs\" role=\"tablist\" aria-label=\"Open documents\">\n{}\n  <button id=\"newTab\" type=\"button\" title=\"Open a file in a new tab (Ctrl+T)\">+</button>\n</div>",
        cells.join("\n")
    )
}

fn toolbar_html(
    title: &str,
    subtitle: &str,
    can_go_back: bool,
    mode: &str,
    style: &str,
    font: &str,
    csv_align: bool,
) -> String {
    let back_disabled = if can_go_back { "" } else { " disabled" };
    let fit_btn = if mode == "image" || mode == "mermaid" {
        format!(r#"<button class="tb" id="fitBtn" title="Fit to window (F)">{ICON_FIT}</button>"#)
    } else {
        String::new()
    };
    let align_btn = format!(
        r#"<button class="tb" id="alignBtn" aria-pressed="{csv_align}" title="Align columns">{ICON_ALIGN}</button>"#
    );
    let dims = if mode == "image" {
        r#"<span id="dims" class="dims"></span>"#
    } else {
        ""
    };
    let label = escape(title);
    let sub = if subtitle.is_empty() {
        String::new()
    } else {
        format!(
            r#" <span style="color:var(--fg-faint)">{}</span>"#,
            escape(subtitle)
        )
    };
    let fonts: Vec<(&str, &str)> = FONTS.iter().map(|f| (*f, font_label(f))).collect();
    let styles: Vec<(&str, &str)> = STYLES.iter().map(|s| (*s, style_label(s))).collect();
    let font_menu = choice_menu_html("fontMenu", "font", "Font", &fonts, font, false, false);
    let style_menu = choice_menu_html("styleMenu", "style", "Style", &styles, style, true, true);
    format!(
        r#"<div id="bar">
  <button class="tb" id="sidebarBtn" title="Toggle sidebar (Ctrl+B)">{ICON_PANEL}</button>
  <button class="tb" id="backBtn" title="Back ([)"{back_disabled}>{ICON_BACK}</button>
  <button class="tb" id="openBtn" title="Open file (Ctrl+O)">{ICON_OPEN}</button>
  <button class="tb" id="reloadBtn" title="Rebuild this tab from disk (F5)">{ICON_RELOAD}</button>
  <button class="tb" id="findBtn" title="Find in document (Ctrl+F)">{ICON_FIND}</button>
  <div class="sep"></div>
  <div class="title" dir="ltr"><b>{label}</b>{sub} {dims}</div>
  <div class="sep"></div>
  <button class="tb" id="zoomOut" title="Zoom out (Ctrl+-)">{ICON_MINUS}</button>
  <div id="zoomLabel">100%</div>
  <button class="tb" id="zoomIn" title="Zoom in (Ctrl++)">{ICON_PLUS}</button>
  {fit_btn}
  {align_btn}
  <div class="sep"></div>
  <div class="menu-wrap">
    <button class="tb" data-menu="fontMenu" id="fontBtn" title="Font"
            aria-haspopup="menu" aria-expanded="false">{ICON_FONT}</button>
    {font_menu}
  </div>
  <div class="menu-wrap">
    <button class="tb" data-menu="styleMenu" id="styleBtn" title="Style (Ctrl+D cycles)"
            aria-haspopup="menu" aria-expanded="false">{ICON_STYLE}</button>
    {style_menu}
  </div>
</div>"#
    )
}

/// Everything the two trees need, as app.py's `_sidebar` dict.
#[derive(Debug, Clone)]
pub struct Sidebar {
    pub visible: bool,
    pub width: i64,
    pub docs_height: i64,
    pub panes: Map<String, Value>,
    pub docs: Vec<DocNode>,
    pub files: Vec<FsNode>,
}

/// page.py's defaults for a missing sidebar dict: shown, default sizes, empty trees.
impl Default for Sidebar {
    fn default() -> Self {
        Sidebar {
            visible: true,
            width: 264,
            docs_height: 220,
            panes: Map::new(),
            docs: Vec::new(),
            files: Vec::new(),
        }
    }
}

/// The view state a page starts from: page.py's `build_page` keyword arguments that are not
/// the document's own.
#[derive(Debug, Clone)]
pub struct View<'a> {
    pub style: &'a str,
    pub font: &'a str,
    pub zoom: f64,
    pub fit: bool,
    pub scroll: f64,
    pub can_go_back: bool,
    pub tabs: &'a [TabInfo],
    pub active_tab: usize,
    pub sidebar: &'a Sidebar,
    pub csv_align: bool,
    pub find_query: &'a str,
}

/// JSON that is safe inside an inline `<script>`: a path or search text holding `</script>` or
/// `<!--` would otherwise end it early. JSON-escaped, the script still reads `<`, `>` and `&`.
/// Valid because these characters only ever appear inside JSON string literals.
pub fn script_safe(json: &str) -> String {
    json.replace('<', "\\u003c")
        .replace('>', "\\u003e")
        .replace('&', "\\u0026")
}

/// A fresh random token of `bytes` bytes, base64url without padding, as Python's
/// `secrets.token_urlsafe`; `None` when the OS has no randomness to give.
pub fn token(bytes: usize) -> Option<String> {
    use base64::Engine as _;
    let mut buf = vec![0u8; bytes];
    getrandom::getrandom(&mut buf).ok()?;
    Some(base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(buf))
}

/// The scripts that load mermaid.js and then render (page.py): the verified local copy through
/// our protocol when there is one, else the pinned CDN URL with its SRI hash. Both carry the
/// nonce, so the CSP stays nonce-only, as page.py's does. The second script runs once the first
/// has loaded or failed.
fn mermaid_tag(nonce: &str, local: bool) -> String {
    let (src, integrity) = if local {
        (format!("{ORIGIN}{MERMAID_PATH}"), String::new())
    } else {
        let integrity = crate::assets::mermaid_integrity().map_or_else(String::new, |i| {
            format!(r#" integrity="{i}" crossorigin="anonymous""#)
        });
        (MERMAID_CDN.to_string(), integrity)
    };
    format!(
        r#"<script nonce="{nonce}" src="{}"{integrity}></script><script nonce="{nonce}">__mdv_mermaidReady()</script>"#,
        escape(&src)
    )
}

/// Bundled syntect theme per viewer style, standing in for config.py's `STYLE_PYGMENTS`
/// (friendly, github-dark, github-light), which syntect does not ship.
const STYLE_THEMES: [(&str, &str); 4] = [
    ("light", "base16-ocean.light"),
    ("dark", "base16-ocean.dark"),
    ("github", "InspiredGitHub"),
    ("github-ext", "InspiredGitHub"),
];

/// Code colours for every style, each scoped by data-style (styles.py's `pygments_css`): all
/// sets ship in the page so switching style needs no re-render. Built once per process.
fn pygments_css() -> &'static str {
    static CSS: LazyLock<String> = LazyLock::new(|| {
        let themes = ThemeSet::load_defaults().themes;
        let mut out = String::new();
        for (style, name) in STYLE_THEMES {
            let Some(theme) = themes.get(name) else {
                continue;
            };
            let Ok(css) = css_for_theme_with_class_style(theme, CLASS_STYLE) else {
                continue;
            };
            let mut scopes = vec![format!(r#":root[data-style="{style}"] .codehilite"#)];
            if style == "light" {
                // also the default when no attribute is set yet
                scopes.push(":root:not([data-style]) .codehilite".to_string());
            }
            for line in css.lines() {
                // syntect writes each selector list on one line ending in " {".
                if let Some(selectors) = line.strip_suffix(" {") {
                    let scoped: Vec<String> = selectors
                        .split(", ")
                        .flat_map(|sel| scopes.iter().map(move |s| format!("{s} {sel}")))
                        .collect();
                    out.push_str(&scoped.join(", "));
                    out.push_str(" {");
                } else {
                    out.push_str(line);
                }
                out.push('\n');
            }
        }
        out
    });
    &CSS
}

/// Assembles a complete page for the webview (page.py's `build_page`).
pub fn build_page(parts: &DocParts, title: &str, view: &View) -> String {
    let style = if STYLES.contains(&view.style) {
        view.style
    } else {
        STYLES.first().copied().unwrap_or("light")
    };
    let font = if FONTS.contains(&view.font) {
        view.font
    } else {
        FONTS.first().copied().unwrap_or("system")
    };
    let mode = parts.mode;
    let sidebar = view.sidebar;
    let single = view.tabs.len() <= 1;
    let width = if sidebar.width > 0 {
        sidebar.width
    } else {
        264
    };
    let docs_h = if sidebar.docs_height > 0 {
        sidebar.docs_height
    } else {
        220
    };
    let cfg = json!({
        "mode": mode, "zoom": view.zoom, "fit": view.fit, "scroll": view.scroll,
        "steps": ZOOM_STEPS, "vector": parts.vector,
        "viewBox": parts.view_box.map(|(w, h)| [w, h]),
        "styles": STYLES, "fonts": FONTS,
        "csv": parts.csv, "csvAlign": view.csv_align, "findQuery": view.find_query, "mermaid": parts.with_mermaid,
        "tabCount": view.tabs.len(), "activeTab": view.active_tab,
        "docsTree": sidebar.docs,
        "filesTree": sidebar.files,
        "panes": sidebar.panes,
        "sidebarWidth": width, "docsHeight": docs_h,
    });
    let cfg_json = script_safe(&cfg.to_string());
    let base_tag = parts.base.as_deref().map_or_else(String::new, |base| {
        let href = format!("{}/", file_url(base).trim_end_matches('/'));
        format!(r#"<base href="{}">"#, escape(&href))
    });
    // No randomness, no scripts: the page still shows the document, with inert controls.
    let nonce = token(16);
    let csp = csp(nonce.as_deref());
    let nonce = nonce.unwrap_or_default();
    let mermaid = if parts.with_mermaid {
        mermaid_tag(&nonce, crate::assets::mermaid_script().is_some())
    } else {
        String::new()
    };
    let body_class = format!(
        "mode-{mode}{}{}{}",
        if single { " single-tab" } else { "" },
        if sidebar.visible { "" } else { " no-sidebar" },
        if parts.csv { " is-csv" } else { "" }
    );
    let toolbar = toolbar_html(
        title,
        &parts.subtitle,
        view.can_go_back,
        mode,
        style,
        font,
        view.csv_align,
    );
    let tabs = tabs_html(view.tabs, view.active_tab);
    let find_bar = find_bar_html();
    let body = &parts.body;
    let page_title = escape(title);
    let pygments_css = pygments_css();
    format!(
        r#"<!doctype html>
<html lang="en" data-style="{style}" data-font="{font}">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<meta http-equiv="Content-Security-Policy" content="{csp}">
<title>{page_title} - {APP_NAME}</title>
{base_tag}
<style>{VIEWER_CSS}
{pygments_css}
</style>
</head>
<body class="{body_class}"
      style="--sidebar-w: {width}px; --docs-h: {docs_h}px">
{toolbar}
{SIDEBAR_HTML}
{tabs}
{find_bar}
<div id="scroller"><div id="content">{body}</div></div>
<div id="toast"></div>
<script nonce="{nonce}">window.__MDV__ = {cfg_json};</script>
<script nonce="{nonce}">{VIEWER_JS}</script>
{mermaid}
</body>
</html>
"#
    )
}

/// The page for a document (page.py's `render_document`): fit only applies to images, and
/// an image always starts at the top.
pub fn render_document(path: &Path, parts: &DocParts, view: &View) -> String {
    let image = parts.mode == "image";
    let view = View {
        fit: view.fit && image,
        scroll: if image { 0.0 } else { view.scroll },
        ..view.clone()
    };
    let title = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    build_page(parts, &title, &view)
}

fn blank(body: String) -> DocParts {
    DocParts {
        body,
        mode: "blank",
        subtitle: String::new(),
        base: None,
        vector: false,
        view_box: None,
        csv: false,
        with_mermaid: false,
    }
}

/// The Start page (page.py's `render_welcome`).
pub fn render_welcome(view: &View) -> String {
    let body = r#"
<div class="mdv-center"><div class="inner">
  <div class="glyph">&#128196;</div>
  <h1>Nothing open</h1>
  <p>Open a Markdown document, a Mermaid sketch, an SVG or an image.</p>
  <button id="pickFile">Open file&hellip;</button>
  <div class="shortcuts">
    <kbd class="hint">Ctrl</kbd>+<kbd class="hint">O</kbd> open &nbsp;&middot;&nbsp;
    <kbd class="hint">Ctrl</kbd>+<kbd class="hint">+</kbd> /
    <kbd class="hint">Ctrl</kbd>+<kbd class="hint">-</kbd> zoom &nbsp;&middot;&nbsp;
    <kbd class="hint">Ctrl</kbd>+<kbd class="hint">0</kbd> reset &nbsp;&middot;&nbsp;
    <kbd class="hint">F</kbd> fit &nbsp;&middot;&nbsp;
    <kbd class="hint">Ctrl</kbd>+<kbd class="hint">T</kbd> new tab &nbsp;&middot;&nbsp;
    <kbd class="hint">1</kbd> light <kbd class="hint">2</kbd> dark
    <kbd class="hint">3</kbd> github <kbd class="hint">4</kbd> github-ext
  </div>
</div></div>"#;
    let view = View {
        zoom: 1.0,
        fit: false,
        scroll: 0.0,
        can_go_back: false,
        csv_align: false,
        find_query: "",
        ..view.clone()
    };
    build_page(&blank(body.to_string()), APP_NAME, &view)
}

/// A page that says what went wrong (page.py's `render_error`).
pub fn render_error(title: &str, message: &str, view: &View) -> String {
    let body = format!(
        r#"<div class="mdv-center"><div class="inner"><div class="glyph">&#9888;</div><h1>{}</h1><p>{}</p><button id="pickFile">Open another file&hellip;</button></div></div>"#,
        escape(title),
        escape(message)
    );
    let view = View {
        zoom: 1.0,
        fit: false,
        scroll: 0.0,
        csv_align: false,
        find_query: "",
        ..view.clone()
    };
    build_page(&blank(body), title, &view)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sidebar::build_doc_tree;
    use std::collections::HashSet;
    use std::path::PathBuf;

    fn doc(body: &str) -> DocParts {
        DocParts {
            body: body.to_string(),
            mode: "doc",
            subtitle: String::new(),
            base: None,
            vector: false,
            view_box: None,
            csv: false,
            with_mermaid: false,
        }
    }

    fn page_with(body: &str, style: &str, sidebar: &Sidebar, find_query: &str) -> String {
        let view = View {
            style,
            font: "system",
            zoom: 1.0,
            fit: false,
            scroll: 0.0,
            can_go_back: false,
            tabs: &[],
            active_tab: 0,
            sidebar,
            csv_align: false,
            find_query,
        };
        build_page(&doc(body), "t", &view)
    }

    fn page(style: &str) -> String {
        page_with("<p>x</p>", style, &Sidebar::default(), "")
    }

    /// The body of the first rule whose selector list names `selector`.
    fn rule_body<'a>(css: &'a str, selector: &str) -> &'a str {
        let at = css.find(selector).unwrap_or_else(|| panic!("{selector}"));
        let open = at + css[at..].find('{').unwrap();
        let close = open + css[open..].find('}').unwrap();
        &css[open..close]
    }

    #[test]
    fn highlighted_code_gets_colour_rules_in_every_style() {
        let body = crate::markdown_render::render_markdown(
            "```rust\n// note\nfn main() { let s = \"x\"; }\n```\n",
        );
        assert!(body.contains(r#"<span class="string quoted double rust">"#));
        assert!(body.contains(r#"<span class="comment line double-slash rust">"#));
        for style in STYLES {
            let html = page_with(&body, style, &Sidebar::default(), "");
            let scope = format!(r#":root[data-style="{style}"] .codehilite"#);
            for class in [".string", ".comment"] {
                assert!(
                    rule_body(&html, &format!("{scope} {class}")).contains("color: #"),
                    "{style} {class}"
                );
            }
        }
        let css = pygments_css();
        let comment = |style: &str| {
            rule_body(
                css,
                &format!(r#":root[data-style="{style}"] .codehilite .comment"#),
            )
        };
        assert_ne!(comment("dark"), comment("light"));
        // Like styles.py: the light rules also apply before the attribute is set.
        assert!(css.contains(":root:not([data-style]) .codehilite .comment"));
        assert!(!css.contains("</"));
    }

    #[test]
    fn page_has_the_ids_the_bridge_shim_keeps_the_explorer_position_with() {
        let html = page("github");
        for id in [r#"id="filesTree""#, r#"id="docsTree""#, r#"id="revealBtn""#] {
            assert!(html.contains(id), "{id} missing from the page");
        }
    }

    fn config(page: &str) -> Value {
        let start = page.find("window.__MDV__ = ").unwrap() + "window.__MDV__ = ".len();
        let end = start + page[start..].find("</script").unwrap();
        serde_json::from_str(page[start..end].trim_end_matches(';')).unwrap()
    }

    /// styles.py's `:root` palette blocks, copied by hand: a change to viewer.css that drops
    /// or alters one fails here.
    const ROOT_BLOCKS: [(&str, &str); 3] = [
        (
            r#":root, :root[data-style="light"] {"#,
            "--bg: #fcfcfd; --fg: #1c1e21; --fg-muted: #5c6370; --fg-faint: #8b919c;",
        ),
        (
            r#":root[data-style="dark"] {"#,
            "--bg: #0d1117; --fg: #e6edf3; --fg-muted: #9198a1; --fg-faint: #6e7681;",
        ),
        (
            r#":root[data-style="github"], :root[data-style="github-ext"] {"#,
            "--bg: #ffffff; --fg: #1f2328; --fg-muted: #59636e; --fg-faint: #818b98;",
        ),
    ];

    #[test]
    fn every_style_gets_the_full_stylesheet_and_its_attribute() {
        for style in STYLES {
            let html = page(style);
            assert!(html.contains(&format!(
                r#"<html lang="en" data-style="{style}" data-font="system">"#
            )));
            for (selector, values) in ROOT_BLOCKS {
                let at = html.find(selector).unwrap_or_else(|| panic!("{selector}"));
                let after = &html[at..];
                let expected = format!("{selector}\n  {values}");
                let expected_crlf = format!("{selector}\r\n  {values}");
                assert!(
                    after.starts_with(&expected) || after.starts_with(&expected_crlf),
                    "{style} {selector}"
                );
            }
            assert!(html.contains(&format!(r#"<button type="button" role="menuitemradio" data-value="{style}" aria-checked="true">"#)));
            assert!(!html.contains("{{") && !html.contains("}}") && !html.contains("%%"));
            assert!(html.contains(&format!("<style>{VIEWER_CSS}\n")));
        }
        // An unknown style falls back to the first, as page.py does.
        assert!(page("neon").contains(r#"data-style="light""#));
    }

    #[test]
    fn only_md_view_scripts_carry_the_nonce() {
        let body = r#"<p>hi</p><script>evil()</script><img src=x onerror="evil()">"#;
        let html = page_with(body, "github", &Sidebar::default(), "");
        let start = html.find("script-src 'nonce-").unwrap() + "script-src 'nonce-".len();
        let nonce = html[start..].split('\'').next().unwrap();
        assert_eq!(nonce.len(), 22);
        assert_eq!(html.matches(&format!(r#"nonce="{nonce}""#)).count(), 2);
        assert!(html.contains(&format!(r#"<script nonce="{nonce}">{VIEWER_JS}</script>"#)));
        assert!(html.contains("<script>evil()</script>"));
        assert!(html.contains(&format!(r#"content="{}""#, csp(Some(nonce)))));
        assert!(html.contains("form-action 'none'"));
        assert!(
            !page("github").contains(nonce),
            "every page gets a fresh nonce"
        );
    }

    #[test]
    fn mermaid_loads_from_our_protocol_or_the_pinned_cdn_with_the_nonce() {
        let local = mermaid_tag("N", true);
        assert_eq!(
            local,
            format!(
                r#"<script nonce="N" src="{ORIGIN}/asset/mermaid.min.js"></script><script nonce="N">__mdv_mermaidReady()</script>"#
            )
        );
        let cdn = mermaid_tag("N", false);
        assert!(cdn.starts_with(&format!(
            r#"<script nonce="N" src="{MERMAID_CDN}" integrity="sha256-"#
        )));
        assert!(cdn.contains(
            r#"crossorigin="anonymous"></script><script nonce="N">__mdv_mermaidReady()</script>"#
        ));
    }

    #[test]
    fn only_a_page_with_a_diagram_loads_mermaid_and_the_csp_never_changes() {
        let sidebar = Sidebar::default();
        let view = View {
            style: "github",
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
        let plain = build_page(&doc("<p>x</p>"), "t", &view);
        assert!(!plain.contains("__mdv_mermaidReady()</script>"));
        let parts = DocParts {
            with_mermaid: true,
            ..doc(
                r#"<div class="mermaid-figure"><pre class="mermaid" data-src="graph TD">graph TD</pre></div>"#,
            )
        };
        let html = build_page(&parts, "t", &view);
        let start = html.find("script-src 'nonce-").unwrap() + "script-src 'nonce-".len();
        let nonce = html[start..].split('\'').next().unwrap();
        // Whichever source is used, page.py's nonce-only policy covers it: no CDN origin.
        assert!(html.contains(&format!(r#"content="{}""#, csp(Some(nonce)))));
        assert!(!csp(Some(nonce)).contains("jsdelivr"));
        assert!(html.contains(&format!(
            r#"<script nonce="{nonce}">__mdv_mermaidReady()</script>"#
        )));
        assert_eq!(html.matches(&format!(r#"nonce="{nonce}""#)).count(), 4);
    }

    #[test]
    fn find_query_and_paths_cannot_close_the_config_script() {
        let hostile = "/home/me/</script><meta http-equiv=refresh content=0;url=x>&/notes.md";
        let sidebar = Sidebar {
            docs: build_doc_tree(
                &[PathBuf::from(hostile)],
                0,
                &HashSet::new(),
                &HashSet::new(),
            ),
            ..Sidebar::default()
        };
        for query in ["</script><b>x</b>", "<!--<script></script>"] {
            let html = page_with("<p>x</p>", "github", &sidebar, query);
            assert!(!html.contains("</script><meta"));
            let cfg = config(&html);
            assert_eq!(cfg["findQuery"], json!(query));
            assert!(cfg["docsTree"].to_string().contains("notes.md"));
            let start = html.find("window.__MDV__ = ").unwrap();
            let end = start + html[start..].find("</script>").unwrap();
            assert!(!html[start..end].contains("<!--") && !html[start..end].contains("<script"));
            assert!(html[start..end].contains("\\u003c/script\\u003e"));
        }
    }

    #[test]
    fn config_carries_the_view_state_page_py_sends() {
        let sidebar = Sidebar {
            visible: false,
            width: 300,
            docs_height: 0,
            ..Sidebar::default()
        };
        let html = page_with("<p>x</p>", "dark", &sidebar, "q");
        let cfg = config(&html);
        let keys: Vec<&str> = cfg
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        let mut want = vec![
            "mode",
            "zoom",
            "fit",
            "scroll",
            "steps",
            "vector",
            "viewBox",
            "styles",
            "fonts",
            "csv",
            "csvAlign",
            "findQuery",
            "mermaid",
            "tabCount",
            "activeTab",
            "docsTree",
            "filesTree",
            "panes",
            "sidebarWidth",
            "docsHeight",
        ];
        let mut got = keys.clone();
        got.sort_unstable();
        want.sort_unstable();
        assert_eq!(got, want);
        assert_eq!(
            (cfg["sidebarWidth"].clone(), cfg["docsHeight"].clone()),
            (json!(300), json!(220))
        );
        assert!(html.contains(r#"<body class="mode-doc single-tab no-sidebar""#));
        assert!(html.contains("--sidebar-w: 300px; --docs-h: 220px"));
    }

    #[test]
    fn base_points_at_the_documents_folder_through_the_protocol() {
        let dir = tempfile::tempdir().unwrap();
        let parts = DocParts {
            base: Some(dir.path().to_path_buf()),
            ..doc(r#"<p>x</p><base href="https://example.com/">"#)
        };
        let sidebar = Sidebar::default();
        let view = View {
            style: "github",
            font: "system",
            zoom: 1.0,
            fit: true,
            scroll: 0.5,
            can_go_back: false,
            tabs: &[],
            active_tab: 0,
            sidebar: &sidebar,
            csv_align: false,
            find_query: "",
        };
        let html = render_document(&dir.path().join("a.md"), &parts, &view);
        let href = format!("{}/", file_url(dir.path()));
        let ours = html
            .find(&format!(r#"<base href="{}">"#, escape(&href)))
            .unwrap();
        // HTML uses the first <base>: a document's own, in the body, comes after ours.
        assert!(ours < html.find(r#"<base href="https:"#).unwrap());
        let cfg = config(&html);
        // Fit only applies to images.
        assert_eq!(
            (cfg["fit"].clone(), cfg["scroll"].clone()),
            (json!(false), json!(0.5))
        );
        assert!(html.contains("<title>a.md - md-view</title>"));
    }

    #[test]
    fn welcome_and_error_pages_have_no_inline_handlers() {
        let sidebar = Sidebar::default();
        let tabs = [TabInfo {
            title: "Start".into(),
            path: String::new(),
            stale: false,
        }];
        let view = View {
            style: "github",
            font: "system",
            zoom: 2.0,
            fit: false,
            scroll: 0.0,
            can_go_back: false,
            tabs: &tabs,
            active_tab: 0,
            sidebar: &sidebar,
            csv_align: false,
            find_query: "",
        };
        for html in [render_welcome(&view), render_error("x", "<y>", &view)] {
            assert!(!html.contains("onclick="));
            assert!(html.contains(r#"id="pickFile""#));
            assert!(html.contains(r#"<body class="mode-blank single-tab""#));
            assert!(html.contains(
                r#"title="Start"><span class="dot"></span><span class="label">Start</span>"#
            ));
        }
        assert!(render_error("x", "<y>", &view).contains("<p>&lt;y&gt;</p>"));
    }

    #[test]
    fn tokens_are_url_safe_and_the_bridge_key_matches_the_viewer_pattern() {
        let key = token(32).unwrap();
        assert_eq!(key.len(), 43);
        assert!(key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'));
        assert_ne!(token(32), Some(key));
    }
}
