//! Page HTML assembly (port of page.py and styles.py).

use crate::config::{style_bg, style_label};
use crate::sidebar::TreeNode;

/// JSON that is safe inside an inline `<script>`: every `<` becomes the escape `\u003c`, so neither
/// `</script>` nor `<!--` (which can make the parser skip the real `</script>`) reaches the HTML parser.
/// Valid because `<` only ever appears inside JSON string literals here.
fn script_safe(json: &str) -> String {
    json.replace('<', "\\u003c")
}

/// 16 random bytes, hex: the nonce that lets only the page's own script run.
fn random_nonce() -> Result<String, getrandom::Error> {
    let mut bytes = [0u8; 16];
    getrandom::getrandom(&mut bytes)?;
    Ok(hex::encode(bytes))
}

/// Assembles the full HTML page shell matching py-md-view's page.py.
/// `roots` start the explorer. The active document is not embedded: once the page is ready its
/// script asks the host to `refresh`, which keeps the page small (wry's `with_html` caps it on Windows).
pub fn build_page(
    style: &str,
    font: &str,
    zoom: f64,
    csv_aligned: bool,
    roots: &[TreeNode],
) -> String {
    // A fixed fallback still blocks documents: the CSP has no 'unsafe-inline', so onerror= and the
    // like never run, and <script> elements inserted with innerHTML never execute.
    let nonce = random_nonce().unwrap_or_else(|_| "md-view-nonce".to_string());
    let bg = style_bg(style);
    let fg = match style {
        "dark" => "#c9d1d9",
        "github" => "#24292e",
        "github-ext" => "#24292e",
        _ => "#1f2328",
    };
    let border = match style {
        "dark" => "#30363d",
        "github" => "#e1e4e8",
        "github-ext" => "#e1e4e8",
        _ => "#d0d7de",
    };
    let sidebar_bg = match style {
        "dark" => "#161b22",
        "github" => "#f6f8fa",
        "github-ext" => "#f6f8fa",
        _ => "#f6f8fa",
    };
    let label = style_label(style);
    let zoom_str = format!("{:.2}", zoom);

    let tree_json = script_safe(&serde_json::to_string(roots).unwrap_or_else(|_| "[]".into()));

    format!(
        r#"<!DOCTYPE html>
<html>
<head>
<meta http-equiv="Content-Security-Policy" content="default-src 'self' file: data: blob: https:; script-src 'nonce-{nonce}'; style-src 'unsafe-inline' file:; img-src file: data: blob: https:; object-src 'none'; frame-src 'none'; form-action 'none';">
<meta charset="utf-8">
<style>
:root {{
    --bg: {bg};
    --fg: {fg};
    --border: {border};
    --sidebar-bg: {sidebar_bg};
}}
body {{
    background-color: var(--bg);
    color: var(--fg);
    font-family: {font}, -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, sans-serif;
    margin: 0;
    padding: 0;
    display: flex;
    height: 100vh;
    overflow: hidden;
}}
#sidebar {{
    width: 260px;
    background-color: var(--sidebar-bg);
    border-right: 1px solid var(--border);
    display: flex;
    flex-direction: column;
    user-select: none;
}}
#sidebar-header {{
    padding: 12px;
    font-weight: bold;
    border-bottom: 1px solid var(--border);
    font-size: 14px;
}}
.pane-title {{
    padding: 8px 12px 4px;
    font-size: 11px;
    font-weight: bold;
    text-transform: uppercase;
    opacity: .7;
}}
#docs-list {{
    max-height: 35%;
    overflow-y: auto;
    padding: 0 8px 8px;
    font-size: 13px;
    border-bottom: 1px solid var(--border);
}}
#sidebar-content {{
    flex: 1;
    overflow-y: auto;
    padding: 0 8px 8px;
    font-size: 13px;
}}
.tree-item.active {{
    background-color: var(--border);
    font-weight: bold;
}}
.tree-empty {{
    padding: 3px 6px;
    opacity: .6;
    font-style: italic;
}}
.tree-item {{
    padding: 3px 6px;
    cursor: pointer;
    border-radius: 3px;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
}}
.tree-item:hover {{
    background-color: var(--border);
}}
#main-area {{
    flex: 1;
    display: flex;
    flex-direction: column;
    overflow: hidden;
}}
#toolbar {{
    height: 40px;
    background-color: var(--sidebar-bg);
    border-bottom: 1px solid var(--border);
    display: flex;
    align-items: center;
    padding: 0 12px;
    gap: 8px;
}}
.toolbar-btn {{
    background: none;
    border: 1px solid var(--border);
    border-radius: 4px;
    padding: 4px 8px;
    cursor: pointer;
    color: var(--fg);
    font-size: 13px;
}}
.toolbar-btn:hover {{
    background-color: var(--border);
}}
#content {{
    flex: 1;
    overflow: auto;
    padding: 40px;
}}
#doc pre, #doc code {{ font-family: ui-monospace, Consolas, monospace; }}
#doc pre {{ overflow: auto; padding: 12px; border: 1px solid var(--border); border-radius: 6px; }}
#doc table {{ border-collapse: collapse; }}
#doc th, #doc td {{ border: 1px solid var(--border); padding: 4px 10px; }}
#doc img, #doc svg {{ max-width: 100%; }}
.error {{ color: #f85149; }}
.csv-info {{ opacity: .7; font-size: 13px; }}
</style>
</head>
<body>
<div id="sidebar">
    <div class="pane-title">Open documents</div>
    <div id="docs-list"><div class="tree-empty">None</div></div>
    <div class="pane-title">Explorer</div>
    <div id="sidebar-content"></div>
</div>
<div id="main-area">
    <div id="toolbar">
        <button class="toolbar-btn" id="btn-sidebar">📁 Sidebar</button>
        <button class="toolbar-btn" id="btn-open">📂 Open</button>
        <button class="toolbar-btn" id="btn-refresh">🔄 Refresh</button>
        <span style="flex: 1;"></span>
        <button class="toolbar-btn" id="btn-zoom-out">➖</button>
        <span style="font-size: 12px;">Zoom: <span id="zoom-label">{zoom_str}</span></span>
        <button class="toolbar-btn" id="btn-zoom-in">➕</button>
    </div>
    <div id="content"><div id="doc">
        <h1>md-view</h1>
        <p>Style: {style} ({label}), Font: {font}, CSV Aligned: {csv_aligned}</p>
        <p>Ready. Use the top toolbar or sidebar to open documents.</p>
    </div></div>
</div>
<script nonce="{nonce}">
const initialTree = {tree_json};
const api = () => window.pywebview.api;
// The CSP blocks inline event-handler attributes, so the toolbar is wired up here.
[['btn-sidebar', 'toggle_sidebar'], ['btn-open', 'open_file'], ['btn-refresh', 'refresh'],
 ['btn-zoom-out', 'zoom_out'], ['btn-zoom-in', 'zoom_in']].forEach(([id, method]) =>
    document.getElementById(id).addEventListener('click', () => api()[method]()));
function treeRow(node, indent) {{
    const div = document.createElement('div');
    div.className = 'tree-item';
    div.style.paddingLeft = (indent * 12 + 6) + 'px';
    div.title = node.path;
    return div;
}}
// A grey row in place of a folder's children: "empty", or why they could not be listed.
function noteRow(text, indent) {{
    const div = document.createElement('div');
    div.className = 'tree-empty';
    div.style.paddingLeft = (indent * 12 + 6) + 'px';
    div.textContent = text;
    return div;
}}
// Folders load their children from the host the first time they open.
function renderTree(nodes, container, indent = 0) {{
    container.innerHTML = '';
    if (!nodes.length) container.appendChild(noteRow('empty', indent));
    nodes.forEach(node => {{
        const div = treeRow(node, indent);
        container.appendChild(div);
        if (!node.is_dir) {{
            div.textContent = '📄 ' + node.name;
            div.onclick = () => api().open_path(node.path);
            return;
        }}
        const kids = document.createElement('div');
        container.appendChild(kids);
        let open = false, loaded = false;
        const draw = () => {{
            div.textContent = (open ? '▾ 📂 ' : '▸ 📁 ') + node.name;
            kids.style.display = open ? '' : 'none';
        }};
        div.onclick = async () => {{
            // A folder whose listing failed stays open and retries.
            open = !open || !loaded;
            draw();
            if (open && !loaded) {{
                loaded = true;
                try {{
                    renderTree(await api().list_dir(node.path), kids, indent + 1);
                }} catch (e) {{
                    loaded = false;
                    kids.replaceChildren(noteRow('error: ' + (e && e.message || e), indent + 1));
                }}
            }}
        }};
        draw();
        if (node.expanded) div.onclick();
    }});
}}
window.setDocs = (docs, active) => {{
    const list = document.getElementById('docs-list');
    list.innerHTML = '';
    docs.forEach((d, i) => {{
        const div = treeRow(d, 0);
        div.textContent = '📄 ' + d.name;
        if (i === active) div.classList.add('active');
        div.onclick = () => api().activate_doc(i);
        list.appendChild(div);
    }});
}};
window.showDocument = (html, title) => {{
    document.getElementById('doc').innerHTML = html;
    document.getElementById('content').scrollTop = 0;
    document.title = title ? title + ' - md-view' : 'md-view';
}};
window.setZoom = z => {{
    document.getElementById('doc').style.zoom = z;
    document.getElementById('zoom-label').textContent = z.toFixed(2);
}};
window.toggleSidebar = () => {{
    const s = document.getElementById('sidebar');
    s.style.display = s.style.display === 'none' ? '' : 'none';
}};
window.setZoom({zoom_str});
renderTree(initialTree, document.getElementById('sidebar-content'));
// The host paints the documents named on the command line.
api().refresh();
</script>
</body>
</html>"#,
        bg = bg,
        fg = fg,
        border = border,
        sidebar_bg = sidebar_bg,
        style = style,
        label = label,
        font = font,
        zoom_str = zoom_str,
        csv_aligned = csv_aligned,
        tree_json = tree_json,
        nonce = nonce
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(name: &str) -> TreeNode {
        TreeNode {
            id: name.into(),
            name: name.into(),
            path: name.into(),
            is_dir: false,
            expanded: false,
            children: None,
        }
    }

    #[test]
    fn test_build_page() {
        let html = build_page("github-ext", "system", 1.0, false, &[node("</script>")]);
        assert!(html.contains("sidebar"));
        assert!(html.contains("toolbar"));
        assert!(html.contains("renderTree"));
        // A value holding </script> must not end the page's script early.
        assert_eq!(html.matches("</script>").count(), 1);
    }

    #[test]
    fn comment_open_in_a_value_cannot_swallow_the_closing_tag() {
        let html = build_page(
            "github",
            "system",
            1.0,
            false,
            &[node("<!-- <script></script>")],
        );
        assert!(!html.contains("<!--"));
        assert_eq!(html.matches("<script").count(), 1);
        assert_eq!(html.matches("</script>").count(), 1);
    }

    #[test]
    fn page_asks_the_host_to_paint_instead_of_embedding_the_document() {
        let html = build_page("github", "system", 1.0, false, &[]);
        assert!(html.contains("api().refresh();\n</script>"));
        // No document goes in, so the page stays a few KiB whatever is opened.
        assert!(html.len() < 64 * 1024);
    }

    #[test]
    fn a_folder_that_cannot_be_listed_shows_why() {
        let html = build_page("github", "system", 1.0, false, &[]);
        assert!(html.contains("kids.replaceChildren(noteRow('error: '"));
    }

    fn nonce_of(html: &str) -> Option<&str> {
        let start = html.find("script-src 'nonce-")? + "script-src 'nonce-".len();
        html.get(start..)?.split('\'').next()
    }

    #[test]
    fn page_has_a_csp_whose_nonce_is_on_the_script() {
        let html = build_page("github", "system", 1.0, false, &[]);
        assert!(html.contains(
            r#"<head>
<meta http-equiv="Content-Security-Policy""#
        ));
        let nonce = nonce_of(&html).unwrap();
        assert!(!nonce.is_empty());
        assert!(html.contains(&format!(r#"<script nonce="{nonce}">"#)));
        assert!(!html.contains("onclick="));
        let again = build_page("github", "system", 1.0, false, &[]);
        assert_ne!(nonce_of(&again), Some(nonce));
    }
}
