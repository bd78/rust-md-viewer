# Parity Tracking (py-md-view vs rust-md-viewer)

- Markdown rendering & extras (tables, footnotes, def lists, mermaid fences): done (PR #38)
- Admonitions (`!!! type "Title"`, nested) and abbreviations (`*[ABBR]: title` to `<abbr title>`): partial (PR pending): only in column 0 (top level or inside another admonition), not inside lists or block quotes
- Task lists (`- [ ]`/`- [x]` to a disabled checkbox in `li.task-item`): done (PR pending), with py-md-view's quirk: items of a loose list keep the literal `[ ]`
- Heading ids and permalinks (Python-Markdown `toc` slugs, `_1`/`_2` duplicates, explicit `{#id}`, empty `headerlink` anchor), so `[x](#some-title)` links scroll: done (PR pending); `data-toc-label` is not read
- Mermaid standalone diagrams & CDN fallback / verification (`assets.rs`): partial: `.mmd`/`.mermaid` files and fences render from a hash-checked local copy (next to the program, then the user cache) or the pinned CDN URL with its SRI hash; `--fetch-assets`, the background fetch, the repaint when mermaid arrives and `--no-mermaid` are not done
- Code highlighting coloured per style (codehilite markup, `pygments_css` scoped by `data-style`): partial: fenced code with a language is coloured in every style from syntect's bundled themes (base16-ocean light/dark, InspiredGitHub), which approximate but do not match Pygments' friendly, github-dark and github-light colours
- CSV/TSV table viewer with delimiter sniffing, row cap and aligned columns: done (PR #39)
- Raster images & SVG rendering with natural sizing: done (PR #39)
- Multi-tab navigation with bounded history, back/forward stack, and scroll state: done: tabs (PR #36, #38), per-tab Back/Forward (`[`, `]`, Alt+Left, Back button) (PR #47), and a per-tab scroll position kept across reload, tab switch and CSV alignment, reset by links and Back/Forward (PR #48)
- Sidebar file explorer & open documents tree with lazy expansion & Reveal: done (PR #36)
- File modification watcher with stability debounce & stale tab marking (T4.3): done: open files polled every 0.7 s, a change must hold still 150 ms; the active tab reloads keeping its scroll, a background tab gets a dot and reloads when selected; `--no-watch` turns it off (audit finding 10; PR #40 only had the unwired check)
- Link classification & network/UNC path confirmation prompts (T4.4): done (PR #41)
- Local content CSP and custom protocol security: done (PR #36)
- Windows file association registration (--register / --unregister): done (PR pending): HKCU ProgIDs, extension defaults, `OpenWithProgids`, right-click verb for documents and images, unregister resets only our defaults; Explorer is not notified (`SHChangeNotify` needs `unsafe`), so a sign-out may be needed
- Single instance lock and inter-process hand-off (`instance.lock`, loopback port + token in `instance.json`, tabs + raise, `--new-window`): done (PR pending)
- Wry / tao WebView2 desktop host with console window suppression on Windows: done (PR #35, #36, #37)
