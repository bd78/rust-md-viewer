//! Page HTML assembly (port of page.py and styles.py).

use crate::config::{style_bg, style_label};
use crate::sidebar::list_directory_json;
use std::collections::HashSet;
use std::path::PathBuf;

/// Assembles the full HTML page shell matching py-md-view's page.py.
pub fn build_page(style: &str, font: &str, zoom: f64, csv_aligned: bool) -> String {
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

    // Populate initial file tree from current directory
    let current_dir = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let tree_nodes = list_directory_json(&current_dir, &HashSet::new(), 3, 0);
    let tree_json = serde_json::to_string(&tree_nodes).unwrap_or_else(|_| "[]".to_string());

    format!(
        r#"<!DOCTYPE html>
<html>
<head>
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
#sidebar-content {{
    flex: 1;
    overflow-y: auto;
    padding: 8px;
    font-size: 13px;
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
    overflow-y: auto;
    padding: 40px;
}}
</style>
</head>
<body>
<div id="sidebar">
    <div id="sidebar-header">File Explorer</div>
    <div id="sidebar-content" id="tree-root"></div>
</div>
<div id="main-area">
    <div id="toolbar">
        <button class="toolbar-btn" onclick="window.pywebview.api.toggle_sidebar()">📁 Sidebar</button>
        <button class="toolbar-btn" onclick="window.pywebview.api.open_file()">📂 Open</button>
        <button class="toolbar-btn" onclick="window.pywebview.api.refresh()">🔄 Refresh</button>
        <span style="flex: 1;"></span>
        <button class="toolbar-btn" onclick="window.pywebview.api.zoom_out()">➖</button>
        <span style="font-size: 12px;">Zoom: {zoom_str}</span>
        <button class="toolbar-btn" onclick="window.pywebview.api.zoom_in()">➕</button>
    </div>
    <div id="content">
        <h1>md-view</h1>
        <p>Style: {style} ({label}), Font: {font}, CSV Aligned: {csv_aligned}</p>
        <p>Ready. Use the top toolbar or sidebar to open documents.</p>
    </div>
</div>
<script>
const initialTree = {tree_json};
function renderTree(nodes, container, indent = 0) {{
    container.innerHTML = '';
    nodes.forEach(node => {{
        const div = document.createElement('div');
        div.className = 'tree-item';
        div.style.paddingLeft = (indent * 12 + 6) + 'px';
        div.textContent = (node.is_dir ? '📁 ' : '📄 ') + node.name;
        div.title = node.path;
        div.onclick = () => {{
            if (node.is_dir) {{
                // toggle expansion in future IPC calls
            }} else {{
                window.pywebview.api.open_path(node.path);
            }}
        }};
        container.appendChild(div);
        if (node.children && node.children.length > 0) {{
            const childContainer = document.createElement('div');
            renderTree(node.children, childContainer, indent + 1);
            container.appendChild(childContainer);
        }}
    }});
}}
window.addEventListener('pywebviewready', () => {{
    const root = document.getElementById('sidebar-content');
    renderTree(initialTree, root);
}});
// Fallback if event already fired
if (window.pywebview) {{
    const root = document.getElementById('sidebar-content');
    renderTree(initialTree, root);
}}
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
        tree_json = tree_json
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_build_page() {
        let html = build_page("github-ext", "system", 1.0, false);
        assert!(html.contains("sidebar"));
        assert!(html.contains("toolbar"));
        assert!(html.contains("renderTree"));
    }
}
