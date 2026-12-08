# Parity tracking (py-md-view vs rust-md-viewer)

One line per feature of py-md-view's ~README.md~: state (done, partial, not started) and the pull request that
delivered it. PR #51 is audit findings 7 to 15 in ~todo.md~; PR #52 ported the remaining tasks.
"Done" for the page features (styles, fonts, find, zoom, shortcuts) means py-md-view's CSS and script run unchanged;
the side-by-side comparison of T7.1 was accepted by the person without being run.

## Documents

- Markdown blocks and inline (paragraphs, lists, quotes, tables, emphasis, links, hard breaks, no smart quotes or strikethrough): done (PR #38); checked against py-md-view by golden files (PR #51). Tables keep pulldown-cmark's `style="text-align: left"` without the trailing `;`. List indentation follows Python-Markdown (PR #52): nested blocks need 4 spaces, so a marker indented 1 to 3 spaces is a sibling item and a paragraph indented less than 4 spaces after a blank line ends the list. Still CommonMark's (not Python-Markdown's): a list may interrupt a paragraph (`text` then `- a` on the next line is a list), a change of bullet (`-` then `*`) or of list type without a blank line starts a new list, `1)` is an ordered marker, a list is loose or tight as a whole (Python decides per item), and fenced code inside a list item is code
- Heading ids and permalinks (Python-Markdown `toc` slugs, `_1`/`_2` duplicates, explicit `{#id}`, empty `headerlink` anchor), so `[x](#some-title)` links scroll: done (PR #50); `data-toc-label` is removed from headings as toc.py does (PR #52); `#Heading` with no space after the hashes is a heading, at the start of a line outside code, raw HTML and tables (PR #79); a paragraph of several lines over `===` or `---` is not a heading (the `---` is a rule after it), as in Python-Markdown (PR #83); closing hashes are dropped with or without a space before them (`#Heading#`) and kept when spaces follow them, as in Python-Markdown (PR #83); inside a container it is a heading where Python-Markdown reads one: any line of a block quote (`> #x`), a list item's first line (`- #x`) and its lines indented four spaces after a blank line (PR #85); still a paragraph: `- #a` then `    #b` (the second line), and `#` lines in definitions and footnote definitions
- Syntax highlighting (codehilite markup, highlighted only with a language, colours per style): done (PR #49), with the colour difference accepted by the person (2026-12-08): syntect's classes and bundled themes (base16-ocean light/dark, InspiredGitHub) approximate but do not match Pygments' friendly, github-dark and github-light
- Task lists (`- [ ]`/`- [x]` to a disabled checkbox in `li.task-item`): done (PR #51), with py-md-view's quirk: items of a loose list keep the literal `[ ]`
- Admonitions (`!!! type "Title"`, empty title, nested, inside block quotes and in the indented blocks of a list item): done (PR #51; lists and quotes PR #52); on a list item's first line (`- !!! note`): done (PR #75; golden file `list-admonitions`). In a tight item Python-Markdown leaves the body's paragraphs without `<p>` and the port wraps them (looseness is decided per list, see above)
- Abbreviations (`*[ABBR]: title` to `<abbr title>`): done (PR #51); definitions are found where admonitions are
- Definition lists: done (PR #38)
- Footnotes: done (PR #38, PR #52): Python-Markdown's markup (`sup#fnref:x`, `div.footnote` list in definition order with back links, `fnref2:x` for a second reference, unknown labels left as text)
- attr_list (`{: .cls #id key=value }` on paragraphs, list items, headings, terms, definitions, table cells, and right after emphasis, links, images and code; attributes in Python-Markdown's sorted order): done (PR #52). `markdown="1"`/`"block"` in raw HTML (md_in_html): partial (PR #52): block-level elements (`div`, `section`, `details`, `table`, `ul`…, and any block or span tag with `markdown="block"`) read their content as Markdown, and `markdown="0"` keeps any of them raw; an opening tag split over several lines is read; span mode (`markdown="span"`, or `markdown="1"` on `p`, `li`, `td`, `dd`…) reads it as inline Markdown. Still raw: span-mode headings, span content that is not one paragraph to pulldown-cmark (a blank line, a `#` or `-` line, content starting with a comment), and an unclosed span element; a Markdown list straight inside a block-mode `<ul>`/`<ol>` adds its items to the element, as Python-Markdown does (PR #83); a `markdown` attribute inside a plain raw HTML block is read, where Python-Markdown ignores it
- Raw HTML (`<p align>`, `<details>`, `<kbd>`, inline `<svg>`, `<img width>`), with `<script>` removed, `<meta>` made inert and `name=` renamed: done (PR #36, #38); a raw `<meta>` line is not wrapped in `<p>` as Python-Markdown does
- Mermaid fences in Markdown: done (PR #46, PR #52): ```` ```mermaid ````, `~~~mermaid` and the `{ .mermaid }`/`{mermaid}` wrapper forms become diagrams. Rust differs on purpose: a fence indented inside a list item is a diagram (py-md-view shows inline code)
- Mermaid files (`.mmd`, `.mermaid`, the whole file is one diagram): done (PR #46)
- mermaid.js: done (PR #46, PR #52): a hash-checked local copy (next to the program, then the user cache) or the pinned CDN URL with its SRI hash; when neither loads, the page script shows its notice (naming ~md-view --fetch-assets~) and the source in place of each diagram. ~--fetch-assets [--force]~ downloads over https only (timeout, size and redirect caps), checks the SHA-256 and renames into place; a launch with a diagram and no local copy downloads quietly in the background and ~mermaid_missing~ repaints once when it lands; ~--no-mermaid~ leaves the source as text. Not ported: adopting a pre-pinning ~mermaid.min.js~ cache
- CSV/TSV/TAB (delimiter sniffing, one colour per column, bold first row, align toggle remembered, 5,000-row cap): done (PR #39, #40)
- SVG (vector at any zoom): done (PR #39); ~.svgz~: done (PR #52): served inflated, capped at 64 MB of SVG, and sized from its inflated viewBox
- Raster images (~.png .jpg .jpeg .gif .webp .bmp .ico .apng .avif~, fit, zoom, drag): partial (PR #39): shown through the protocol; the size in the toolbar and EXIF orientation come from the WebView, as py-md-view takes them from its engine (~naturalWidth~); not checked in the running app
- Text files (~.txt .log .json .yml .toml .ini .rst~, verbatim, encoding fallbacks, 5 MB cap): done (PR #40)
- Start page and error pages (nothing open, file not found, folder, cannot read, failed to render): done (PR #36, #40)
- Relative images and links resolved from the document's folder, including documents on a network share: done (PR #36; network shares PR #51); checked by a table of `src` forms (PR #52). Differences: an image outside the folders of the open documents (`../x.png`), an absolute `file:` URL and a root-relative `/x.png` do not load (py-md-view's `file:` page showed them); network spellings never reach another host

## Window and navigation

- Tabs (each file a tab, focus an open file, insert after the active tab, close, next/previous, Ctrl+1…9): done (PR #36, #38)
- Back and forward within a tab (~[~, ~]~, Alt+Left, Back button): done (PR #47)
- Scroll position kept across reload, tab switch and CSV alignment: done (PR #48)
- Single instance (~instance.lock~, loopback port and token in ~instance.json~, files handed to the running window as tabs, window raised, ~--new-window~): done (PR #51)
- Refresh (F5 or the toolbar button rebuilds the tab from disk, keeping the scroll): done (PR #48)
- Parsed documents and folder listings cached, so a tab switch does not re-read: done (PR #51). Rendering off the UI thread: done (PR #52): calls from the page run in order on one call thread, as pywebview's API calls do, and the watcher applies changes on its own thread; the page on screen stays until the next one is built, as in py-md-view (it shows no loading state either). The first page is rendered after the window opens, like later pages (PR #78)
- Watching open files (active tab reloads keeping its scroll, a background tab gets a dot and rebuilds when selected, `--no-watch`): done (PR #51)
- Sidebar: open documents tree and computer tree (lazy folders, hidden entries skipped, "… n more" cap, Reveal, remembered width, split, panes and expanded folders): done (PR #36; listing cache, common-folder anchor and drive probing off the UI thread PR #52). Drive letters are probed one thread each (GetLogicalDrives needs `unsafe`); start-up waits at most 250 ms, and a slower drive is added from the next page on
- Links (local documents in the current tab, `http(s)` in the browser, anything else after a question, network paths after a warning): done (PR #41); the questions and the file dialog run on the call thread, without holding the state (PR #52). They have no parent window, so unlike py-md-view they do not block the main window
- Scripts in a document never run (nonce CSP, custom protocol serving only document folders): done (PR #36). Hostile HTML (handlers, ~javascript:~, ~<base>~, ~<meta http-equiv>~, frames, plugins, forms) checked case by case (PR #52); the CSP adds ~base-uri~ to page.py's

## Page features (py-md-view's CSS and script)

- Styles (Light, Dark, GitHub, GitHub Ext; style menu, Ctrl+D, ~1~–~4~; ~--style~/~--light~/~--dark~/~--github~/~--github-ext~; remembered): done (PR #36)
- Fonts (Aa menu, ~--font~, remembered): done (PR #36)
- Find (Ctrl+F, counts, F3, Esc, kept across refresh and tab switch): done (PR #36)
- Zoom and drag (Ctrl+wheel, keys, fit, reflow or magnify per style, ~--zoom~, remembered): done (PR #36); WebView2's own zoom keys are off (wry default) and its browser accelerator keys are off unless ~--debug~, as pywebview does (PR #52)
- Shortcuts (Ctrl+B/O/T/W/Tab, Ctrl+1…9, F5, ~[~/~]~, W, F11): done (PR #36, #47); ~viewer.js~ is byte-identical to Python's ~VIEWER_JS~ and every README shortcut has its handler
- Preferences file (same path and keys as py-md-view, unknown keys kept): done (PR #36)

## Process and platform

- Command line (files, ~--style~ and its short forms, ~--font~, ~--zoom~ and ~--zoom=F~, ~--debug~, ~--version~, ~--new-window~, ~--no-watch~, "no such file" exit 1 before anything opens, ~--help~ with every option and the shortcuts, ~~~ and ~~user~ expanded, ~~user~ as a sibling of the home folder like Python on Windows): done (PR #45, PR #52, PR #83)
- File associations on Windows (~--register~/~--unregister~: HKCU ProgIDs, extension defaults, ~OpenWithProgids~, right-click verb for documents and images, image defaults left alone, unregister resets only our defaults): done (PR #51); Explorer is not notified (~SHChangeNotify~ needs ~unsafe~), so a sign-out may be needed; the executable carries the icon and a version resource (PR #52)
- Window host (wry/tao, WebView2 on Windows, style background, 1100×820, devtools with ~--debug~, no console window in release): done (PR #35, #36, #37, PR #52): window icon, web data in ~<data dir>/WebView2~ with private mode (pywebview's default), context menu only with ~--debug~, and a failed web view names the WebView2 runtime with its download link
