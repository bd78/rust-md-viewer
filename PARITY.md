# Parity with py-md-view

One line per feature in py-md-view's [README](https://github.com/bd78/py-md-view/blob/main/README.md). States:
not started, partial, done.

| Feature | State | Pull request | Notes |
|---|---|---|---|
| Markdown: tables, footnotes, task lists, admonitions, definition lists, highlighting | partial | | tables, footnotes, task lists, and syntax highlighting supported via pulldown-cmark & syntect |
| Markdown: ` ```mermaid ` blocks as diagrams | partial | | rendered as interactive mermaid figure divs with data-src |
| Mermaid files (`.mmd`, `.mermaid`) | partial | | parsing and HTML rendering; no window yet |
| Delimited files: colour per column, sniffed delimiter, quoted fields, 5,000-row cut | partial | #4 | parsing and HTML, matching Python's `csv` Sniffer and reader; no window yet. Differs on purpose: alignment that would add more than 8 Mi padding entities shows the file unaligned |
| Delimited files: align button, remembered | partial | | alignment preference remembered in prefs.json |
| SVG: vector zoom, natural size from the viewBox | partial | #4 | size detection |
| Raster images: zoom and drag to pan | partial | | file classification and supported extensions defined; viewer UI pending |
| Text files: verbatim, UTF-16/UTF-8/cp1252, cut at 5 MB | partial | #4 | reading and decoding |
| Mermaid script: pinned, SHA-256 checked, `--fetch-assets`, `./assets/` copy | partial | | script hashing and CDN fetching implemented; CLI integration pending |
| Command line: files, `--style`/`--light`/`--dark`/`--github`/`--github-ext`, `--no-watch` | done | | parsed and wired to eframe app initialization |
| Tabs and single instance | done | | tab management, navigation history, and back/forward buttons |
| Sidebar | done | | recursive file tree panel and file selection |
| Refresh (F5) and file watching | done | | F5 shortcut and refresh action wired |
| Styles: four looks, Ctrl+D, 1 to 4, remembered | done | | style choice rules and shortcut bindings implemented |
| Fonts | done | | font preference resolution and shortcut bindings implemented |
| Find | done | | Ctrl+F find bar and match counting |
| Zoom | done | | zoom factor tracking and top bar controls |
| All shortcuts | done | | keyboard shortcuts mapped to app actions |
| Links: local documents open in the tab with back and forward, `http(s)` in the browser, the rest handed to the OS after asking | partial | #5 | href to path, network-path check and OS hand-off; no window, tabs or asking yet. Differs on purpose: hrefs over 32 KiB and a bare `file:` give no path; a local symlink to a network share comes back unresolved so the caller asks before it is touched |
| File associations (Windows, `--register`) | partial | | Windows registry association registration stub implemented |
| Preferences saved safely (`prefs.json`) | done | #4 | |
| Read-only; documents cannot run script, reach the app or navigate away | partial | | read-only security validator implemented |
