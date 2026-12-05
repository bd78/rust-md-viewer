# Parity tracking (py-md-view vs rust-md-viewer)

One line per feature of py-md-view's `README.md`: state (done, partial, not started) and the pull request that
delivered it. "This branch" is `feat/audit-findings-7-15` (audit findings 7 to 15 in `todo.md`), not merged yet.
"Done" for the page features (styles, fonts, find, zoom, shortcuts) means py-md-view's CSS and script run unchanged;
the side-by-side comparison of T7.1 is not done yet.

## Documents

- Markdown blocks and inline (paragraphs, lists, quotes, tables, emphasis, links, hard breaks, no smart quotes or strikethrough): done (PR #38); checked against py-md-view by golden files (this branch). Tables keep pulldown-cmark's `style="text-align: left"` without the trailing `;`
- Heading ids and permalinks (Python-Markdown `toc` slugs, `_1`/`_2` duplicates, explicit `{#id}`, empty `headerlink` anchor), so `[x](#some-title)` links scroll: done (PR #50); `data-toc-label` is not read
- Syntax highlighting (codehilite markup, highlighted only with a language, colours per style): partial (PR #49): syntect's classes and bundled themes (base16-ocean light/dark, InspiredGitHub) approximate but do not match Pygments' friendly, github-dark and github-light
- Task lists (`- [ ]`/`- [x]` to a disabled checkbox in `li.task-item`): done (this branch), with py-md-view's quirk: items of a loose list keep the literal `[ ]`
- Admonitions (`!!! type "Title"`, empty title, nested): partial (this branch): only in column 0 (top level or inside another admonition), not inside lists or block quotes
- Abbreviations (`*[ABBR]: title` to `<abbr title>`): partial (this branch): definitions found only in column 0, as admonitions
- Definition lists: done (PR #38)
- Footnotes: partial (PR #38): numbered and linked, but with pulldown-cmark's markup, not Python-Markdown's `div.footnote` list with back links
- attr_list on paragraphs, lists, images and links (`{: .cls }`), and `markdown="1"` in raw HTML: not started (the text stays literal)
- Raw HTML (`<p align>`, `<details>`, `<kbd>`, inline `<svg>`, `<img width>`), with `<script>` removed, `<meta>` made inert and `name=` renamed: done (PR #36, #38); a raw `<meta>` line is not wrapped in `<p>` as Python-Markdown does
- Mermaid fences in Markdown: partial (PR #46): ```` ```mermaid ```` and `~~~mermaid` become diagrams; the `{ .mermaid }` wrapper form stays a code block
- Mermaid files (`.mmd`, `.mermaid`, the whole file is one diagram): done (PR #46)
- mermaid.js: partial (PR #46): a hash-checked local copy (next to the program, then the user cache) or the pinned CDN URL with its SRI hash. When neither loads, the page script shows its notice and the source in place of each diagram, but the notice names `md-view.py --fetch-assets`. Not started: `--fetch-assets [--force]` (answers "not implemented yet"), the download on first use and the repaint when it arrives (`mermaid_missing` answers "not implemented yet"), `--no-mermaid` (warns and is ignored)
- CSV/TSV/TAB (delimiter sniffing, one colour per column, bold first row, align toggle remembered, 5,000-row cap): done (PR #39, #40)
- SVG (vector at any zoom): done (PR #39); `.svgz` is not started (a notice is shown)
- Raster images (`.png .jpg .jpeg .gif .webp .bmp .ico .apng .avif`, fit, zoom, drag): partial (PR #39): shown through the protocol; dimensions and EXIF orientation are not read (T3.4)
- Text files (`.txt .log .json .yml .toml .ini .rst`, verbatim, encoding fallbacks, 5 MB cap): done (PR #40)
- Start page and error pages (nothing open, file not found, folder, cannot read, failed to render): done (PR #36, #40)
- Relative images and links resolved from the document's folder, including documents on a network share: done (PR #36; network shares this branch)

## Window and navigation

- Tabs (each file a tab, focus an open file, insert after the active tab, close, next/previous, Ctrl+1…9): done (PR #36, #38)
- Back and forward within a tab (`[`, `]`, Alt+Left, Back button): done (PR #47)
- Scroll position kept across reload, tab switch and CSV alignment: done (PR #48)
- Single instance (`instance.lock`, loopback port and token in `instance.json`, files handed to the running window as tabs, window raised, `--new-window`): done (this branch)
- Refresh (F5 or the toolbar button rebuilds the tab from disk, keeping the scroll): done (PR #48)
- Parsed documents and folder listings cached, so a tab switch does not re-read: done (this branch). Rendering off the UI thread: not started (a document not seen yet is read and rendered on the UI thread)
- Watching open files (active tab reloads keeping its scroll, a background tab gets a dot and rebuilds when selected, `--no-watch`): done (this branch)
- Sidebar: open documents tree and computer tree (lazy folders, hidden entries skipped, "… n more" cap, Reveal, remembered width, split, panes and expanded folders): partial (PR #36; listing cache this branch): the anchor root is the first document's folder, not the common folder of all of them, and drive letters are probed on the UI thread at start-up
- Links (local documents in the current tab, `http(s)` in the browser, anything else after a question, network paths after a warning): done (PR #41); the questions are shown from the UI thread
- Scripts in a document never run (nonce CSP, custom protocol serving only document folders): done (PR #36)

## Page features (py-md-view's CSS and script)

- Styles (Light, Dark, GitHub, GitHub Ext; style menu, Ctrl+D, `1`–`4`; `--style`/`--light`/`--dark`/`--github`/`--github-ext`; remembered): done (PR #36)
- Fonts (Aa menu, `--font`, remembered): done (PR #36)
- Find (Ctrl+F, counts, F3, Esc, kept across refresh and tab switch): done (PR #36)
- Zoom and drag (Ctrl+wheel, keys, fit, reflow or magnify per style, `--zoom`, remembered): done (PR #36); WebView2's own zoom and accelerator keys are not turned off, so a browser shortcut may act alongside the app's
- Shortcuts (Ctrl+B/O/T/W/Tab, Ctrl+1…9, F5, `[`/`]`, W, F11): done (PR #36, #47)
- Preferences file (same path and keys as py-md-view, unknown keys kept): done (PR #36)

## Process and platform

- Command line (files, `--style` and its short forms, `--font`, `--zoom` and `--zoom=F`, `--debug`, `--version`, `--new-window`, `--no-watch`, "no such file" exit 1): partial (PR #45, this branch): `--help` prints a two-line usage instead of the option list and shortcuts, `~` is not expanded, `--fetch-assets` and `--no-mermaid` are not implemented (see mermaid.js)
- File associations on Windows (`--register`/`--unregister`: HKCU ProgIDs, extension defaults, `OpenWithProgids`, right-click verb for documents and images, image defaults left alone, unregister resets only our defaults): done (this branch); Explorer is not notified (`SHChangeNotify` needs `unsafe`), so a sign-out may be needed, and the program has no icon resource
- Window host (wry/tao, WebView2 on Windows, style background, 1100×820, devtools with `--debug`, no console window in release): partial (PR #35, #36, #37): no window icon, no own web data folder, browser context menu on, and a missing WebView2 runtime gives the raw error without the download link
