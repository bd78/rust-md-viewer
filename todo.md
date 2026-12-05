# rust-md-viewer — TODO to reach py-md-view parity (wry / WebView2 host)

Audit of `E:\dev\perso\py-md-view` (the specification, AGENTS.md rule 2) against this crate. Written for the agent
that will implement it. Every task names the Python source to read, the behaviour to reproduce, and how to prove it.

**Decision taken by the person: the UI is a `wry` + `tao` WebView host (WebView2 on Windows), not egui.** The page
(HTML, CSS, JS) is the same one py-md-view builds; Rust replaces the Python process around it. The person's
decisions: D1 = wry/WebView2; D2 (mermaid engine) and D4 (egui toolchain) vanish with D1 — `mermaid.js` runs in the
webview exactly as in Python; D3 (Windows console) stays, resolved in T6.1 as "do what is needed".

Reading order for the Python side: `README.md`, `md_view/page.py` (page assembly), `md_view/styles.py` (all CSS),
`md_view/viewer_js.py` (all interaction), `md_view/app.py` (state, navigation, the JS⇄Python API), `md_view/documents.py`,
`md_view/markdown_render.py`, `md_view/trees.py`, `md_view/links.py`, `md_view/mermaid_assets.py`,
`md_view/single_instance.py`, `md_view/windows_assoc.py`, `md_view/config.py`, `md_view/cli.py`, `samples/`, and
`tests/` (the tests are executable spec: port the cases that apply).

Workflow rules that bind every task (AGENTS.md): one small branch + PR per task, `cargo fmt --check`,
`cargo clippy --all-targets -- -D warnings`, `cargo test`, no `unwrap/expect/panic/unsafe` in non-test code, a test
that fails without the change, every new dependency's licence (and its whole tree) checked against the allowlist
with `cargo metadata --format-version 1 --all-features` **before** it is committed, assets recorded in
`ATTRIBUTION.md`, `PARITY.md` updated (it is currently deleted in the working tree: recreate it, one line per README
feature with state + PR number). The ported CSS/JS is the author's own code (rule: "may be ported freely").

---

## Status — 2026-11-29 (read this first)

Branch `feat/ipc-open-document`: committed as `dfa51ab` and pushed; **no pull request yet** (the person decides).
`cargo fmt --check`, `cargo clippy --all-targets -- -D warnings` and `cargo test` (98 tests) pass.

**Done on the branch** (files: `Cargo.toml`, `Cargo.lock`, `src/config.rs`, `src/host.rs`, `src/lib.rs`,
`src/page.rs`, `src/sidebar.rs`, `src/viewer.rs` new):
- Host IPC is live (`host.rs`): `open_path`, `open_file` (rfd), `activate_doc`, `refresh`, `list_dir`, `zoom_in/out`,
  `toggle_sidebar`; replies settle the page's promises through `window.__ipcResolve`. CLI paths open at start-up; the
  page asks for them with `api().refresh()` (the document is no longer embedded in the HTML: wry's 2 MiB `with_html`
  limit). The shim uses `with_initialization_script_for_main_only(…, false)` so it exists before the page script.
- Navigation lock-down: only the first load of our page is allowed; http(s) links open in the system browser.
- `viewer.rs::render_document`: Markdown, CSV, text, SVG (as `<img>` data URL, never inline), raster images (base64
  data URL, 64 MiB cap; `base64` 0.22 added, MIT OR Apache-2.0, already in the tree), non-regular files refused,
  `.svgz` and Mermaid show a "not implemented yet" notice.
- Page: nonce + CSP exactly as `page.py:224`, no inline handlers, `<` escaped in embedded JSON.
- Sidebar: "Open documents" pane (flat list today) + "Explorer" with py-md-view's roots (`sidebar::filesystem_roots`)
  and lazy folder expansion; `list_dir` errors on unreadable folders so the page retries.
- `sidebar::build_doc_tree` (port of `trees.build_doc_tree`, tested) exists but is **not wired** to the page yet.

**Next steps, in order:**
1. ~~Maximize bug~~ — done (`WindowEvent::Resized` → `webview.set_bounds`); checked OK by the person.
2. ~~PR #34~~ — squash-merged into main as f529ae0 (2026-11-30). Open CodeRabbit threads left on it, all answered:
   raw `<style>` in Markdown → T1.2/T2.8; sidebar allocations before the 500-row cap (design limit); Unix FIFO
   race (needs unsafe); CSV parse cap fixed in 96a9917 but not re-reviewed by the bot (rate limited).
   Note: the repo has < 10 stars, so CodeRabbit never reviews automatically — post `@coderabbitai review`.
2b. ~~No console window~~ — PR #35 squash-merged into main as ce512ef (2026-11-30), checked by hand by the person.
   Release builds use the Windows GUI subsystem; `--help`/`--version`/errors print to whichever stream exists,
   else an rfd message box.
3. ~~T1.2 + T1.4~~ — PR #36 squash-merged into main as 0667534 (2026-12-03).
   Ported page.py, styles.py, and viewer_js.py verbatim; custom protocol serving all open documents'
   folders with root confinement; full bridge API; explorer scroll memory across page rebuilds and Reveal.
3b. ~~Windows CI build job~~ — PR #37 squash-merged into main as 843a955 (2026-12-03).
   Adds a Windows build and test job (`windows-latest`) to GitHub Actions CI and uploads `md-view.exe` as an artifact.
4. ~~T2.0 - T2.9 (Markdown Rendering)~~ — PR #38 squash-merged into main as efb28cb (2026-12-03).
   Golden tests, Python-Markdown parser options, slugification & permalinks, syntect code highlighting, task lists, mermaid fences, raw HTML pass-through, and image handling.
5. ~~T4.1 & T4.2 (Tab Model, History & Document Cache/Async Rendering)~~ — completed on main (2026-12-03).
   Bounded document cache (max 32), background worker threads for async reading/parsing, and robust TabManager state with history & forward stacks.
6. ~~T3.1 - T3.5 (Document Kinds)~~ — PR #40 squash-merged into main as 8a0defc (2026-12-04).
   Markdown, plain text, CSV/TSV table viewer with row cap and padding, Mermaid assets caching with SHA-256, images/SVG, and Start/welcome/error pages.
7. ~~T4.3 (File Watching)~~ — completed on main (2026-12-04).
   Background polling watcher with stability debounce, active tab auto-refresh keeping scroll, and background tab stale marking.
8. ~~T4.4 (Links & Security Prompts)~~ — PR #41 squash-merged into main as 3a2179e (2026-12-04).
   Link classification, default browser/OS opening, and secure network/UNC path confirmation prompts.
9. ~~T4.5 (Sidebar Model / trees.rs)~~ — completed on main (2026-12-04).
   Filesystem roots, anchor handling, lazy subfolder tree expansion, safe Windows attribute filtering, and document tree building (`build_doc_tree`).
10. ~~T4.6 (File Dialog & Window Commands)~~ — completed on main (2026-12-04).
    Non-blocking file picker using `rfd::FileDialog` with viewable filters and multi-select tab insertion, plus window control bridge commands (fullscreen toggle, close tab).
11. ~~T6.1 (CLI Extension & Tests)~~ — completed on main (2026-12-04).
    Full CLI option parsing (`--zoom`, mutually exclusive styles, `--font`, `--no-watch`, `--no-mermaid`, `--register`, `--unregister`, `--fetch-assets`, `--force`, `--new-window`, `--debug`, `--version`, `--help`), tilde expansion, and Windows release-mode console suppression via message dialogs.

---

## 0. Where things stand (verified in the code) and what D1 changes

The crate has well-tested **helpers** (config, documents, links, cli, tabs, zoom, find, sidebar, watcher,
markdown_render) but the **window shows none of the real work**: `app.rs` is an egui app that puts the *raw source
text* into a read-only `TextEdit`; `render_markdown` already produces HTML that nothing consumes. With a webview that
HTML is exactly what is needed, so most of the existing Rust is on the right path.

Python's split, which the port keeps: **Python/Rust = state, files, navigation, rendering to HTML; JS = everything
visual and interactive** (zoom, fit, find, pan, menus, sidebar rendering, shortcuts, mermaid). Port the JS and CSS
**verbatim**; port the Python logic to Rust.

Bugs in today's Rust code that still matter (fix early, order step 1):
- `config.rs:177` reads `csv_aligned` (default `true`); Python's key is `csv_align`, default `false`. Fix + migrate.
- `style_default` is never written → after the first launch the saved style is ignored on the next start.
- `zoom` pref is never read at start (`ZoomManager::new()` starts at 1.0).
- `find.rs` indexes a lower-cased string with offsets from the original (wrong for ß, İ, Σ…). **Delete with find.rs**
  (find becomes JS) — do not fix.
- `association.rs` shells out to `reg.exe`, registers `.txt/.csv/.svg` as defaults, invents ProgIDs, and its unit test
  `test_register_association_no_panic` **writes the real registry on every `cargo test` on Windows**. Rewrite (T6.3);
  tell the person to check `HKCU\Software\Classes\{.txt,.csv,.svg}` for leftovers.
- Starting with no file argument opens `./README.md` of the cwd (`app.rs:44-60`); Python opens the Start page.
- `list_directory` lists every file; Python lists only viewable extensions and filters hidden entries.
- `documents.rs` says 200 CSV rows; Python shows 5 000.

### What to delete / keep
- **Delete** (egui-only): `app.rs` (rewrite as the host), `shortcuts.rs`, `find.rs`, `zoom.rs` (JS owns zoom; Rust only
  persists the value), the egui `sidebar.rs` rendering (keep the tree *model*, T4.5), `mermaid_render.rs` (duplicate of
  `markdown_render::mermaid_block`), `eframe/egui/egui_extras/syntect-egui`-style dependencies, the TOC builder in
  `markdown_render.rs` (Python computes the TOC and never shows it; keep only heading-id generation).
- **Keep and use**: `security.rs` (CSP and URL policy — now *needed*), `assets.rs` (mermaid.js pin + SHA check +
  cache + fetch), `RAW_META/NAMED_TAG/SCRIPT_TAG/_unname_tags` defences (they protect a real DOM now), `documents.rs`,
  `links.rs`, `config.rs`, `cli.rs`, `watcher.rs`, `tabs.rs` (rewrite semantics, T4.1).

---

## 1. Foundations

### T1.0 Switch the project's recorded decision (docs-only PR, first)
Update `AGENTS.md` ("UI stack: egui" → wry/tao/WebView2, with the trade-off line: pixel-identical to py-md-view
because the page is the same; needs the WebView2 runtime on Windows, WebKitGTK on Linux), `PLAN.md`, and any README
text. `CLAUDE.md` imports AGENTS.md. Standalone PR (rule 12 spirit: no code in it).

### T1.1 Dependencies and window host — `src/main.rs`, `src/host.rs`
Add `wry` and `tao` (both MIT/Apache-2.0 — **verify the whole tree** incl. `webview2-com`, `windows*`, `gtk*`,
`webkit2gtk`, `objc2*` with `cargo metadata`; verify their `rust-version` against the pinned 1.88 and bump the
toolchain in its own PR if needed). Also `rfd` (MIT, file dialogs, message boxes) and `serde_json`.
- One `tao` event loop with a user-event enum (`UiEvent::{Eval(String), OpenPaths(Vec<PathBuf>), FileChanged(..),
  MermaidArrived, Quit…}`) and an `EventLoopProxy` cloned into worker threads (watcher, instance server, async render).
  Never call webview methods off the UI thread.
- Window: title `"md-view"` (T4.1 sets it per tab), inner size **1100×820**, min **420×320**, **window and webview
  background = the style's page background** (`STYLE_BG[style]` in `styles.py`/`page.py`) so dark never flashes white
  (`WebViewBuilder::with_background_color`, tao `with_...` where available); window icon (T6.3 icon).
- `--debug` → `with_devtools(true)` and print Rust errors to stderr; otherwise devtools off, **context menu off**
  where the platform allows (Python: check `app.py` `Viewer.run` for `text_select`, `context_menu`, `easy_drag`
  options and mirror them; pywebview defaults `easy_drag` to True on frameless only).
- F11 fullscreen is a Rust call (`window.set_fullscreen`) triggered from JS via the bridge (T1.3).
- Web view data dir: use a per-user folder under the app data dir (not the exe dir), so it is writable.
- **WebView2 missing**: on Windows 11 it is preinstalled; on failure to create the webview show a message box with the
  Microsoft download link and exit code 1 — never panic.
**Tests:** a headless unit test for event-enum plumbing; the window itself is verified in T7.1.

### T1.2 Page assembly — `src/page.rs`, `assets/viewer.css`/`viewer.js`
Port `page.py` (`build_page`), `styles.py` (`css_for(style, font)`, `STYLE_BG`, `pygments_css`) and `viewer_js.py`.
- Keep the JS and CSS as **files embedded with `include_str!`** (`assets/…`) with the same parameter substitution Python
  does (style, font, zoom, fit, csv_align, sidebar state, mermaid source, CDN fallback, sidebar tree JSON…): read how
  `page.py`/`viewer_js.py` inject them and replicate with explicit placeholders + one `format`-style function.
  Changing nothing in the JS except the bridge (T1.3) is the goal: diffs against Python must stay reviewable.
- The page is **built once** and loaded (`with_html`), not rebuilt per document; documents are swapped in through the
  bridge (`show_document` payload → `#content.innerHTML`), exactly as `app.py` does.
- Pygments CSS: Python emits `pygments_css()` per style (`friendly`, `github-dark`, `github-light`). The Rust highlighter
  (T2.4) must emit class names the CSS covers — either generate the CSS from the highlighter's themes at build/start-up
  or map token classes; decide in T2.4 and keep the two in step.
**Test:** snapshot test that `build_page` output for each style contains the exact `:root` variable block from
`styles.py` (hex values copied) and passes through no unreplaced placeholder (`{{`/`%%`).

### T1.3 JS ⇄ Rust bridge — `src/bridge.rs`
Python's JS calls `window.pywebview.api.<method>(…)` (promise-returning) and Python calls `evaluate_js`. Inventory every
`pywebview.api.*` call in `viewer_js.py` and every `evaluate_js`/`window.__*` call in `app.py` first (write the list into
`bridge.rs` as a doc comment, with argument/return shapes).
- **Shim** injected as an initialization script (`with_initialization_script`) *before* the page script:
  `window.pywebview = { api: new Proxy({}, { get: (_, m) => (...a) => ipcCall(m, a) }) }` where `ipcCall` posts
  `{id, method, args}` through `window.ipc.postMessage(JSON)` and returns a Promise resolved by Rust calling
  `window.__ipcResolve(id, ok, value)` via `evaluate_script`. Dispatch the `pywebviewready` event the Python JS waits
  for (check how it starts up). This keeps `viewer_js.py` unchanged.
- Rust side: `ipc_handler` parses the JSON (hostile input: size cap 1 MB, unknown method → rejected, wrong arg types →
  error, never panic), runs the handler on the UI thread **or** a worker (file I/O, rendering) and answers by
  `UiEvent::Eval`. Only whitelisted methods exist; none takes a raw command or script.
- Rust → JS: build calls with `serde_json::to_string` for every argument (never string concatenation).
- Ignore messages unless the origin is our own page (set a navigation handler that **blocks every navigation away from
  the app page**, incl. `target=_blank`, `window.open`, middle-click, drag-dropped files — Python's `page.py` + CSP
  handle some of this; verify and port).
**Tests:** shim round-trip with a fake dispatcher (id matching, error path, oversize/garbage message), method whitelist.

### T1.4 Local content and CSP — `src/security.rs` (exists), custom protocol
- Documents reference sibling images/SVGs by relative URL. Read `app.py`/`documents.py`/`page.py` to see what Python does
  (`<base href>`/`file://`/inlined). In wry use a **custom protocol** (e.g. `mdview://doc/…`) that serves files **only
  under** the folder of the open document (and the folders of other open tabs?) — decide by matching Python's
  behaviour: canonicalise, refuse `..` escapes, refuse UNC/network paths, refuse non-regular files, cap size, set the
  right `Content-Type`, `Cache-Control: no-store`. Percent-decoding, `file://` and Windows drive/UNC handling is
  `links::path_from_href` (already ported; reuse).
- CSP exactly as `page.py` sets it (scripts only from the page and the mermaid origin/inline nonce as Python does,
  `img-src` incl. `https:`/`data:`/our scheme, no `connect-src` beyond what mermaid needs). `security.rs` today only
  has fragments — finish it and test the header string and the sanitiser together.
- `RAW_META/NAMED_TAG/SCRIPT_TAG/_unname_tags`: keep; they strip `<meta http-equiv=refresh>`, `<script>`, `<base>`,
  named-tag clobbering etc. Add: `on*` attributes, `javascript:` URLs, `<iframe/object/embed/form>` neutralised
  (match the Python behaviour first; anything stricter must not change legitimate README HTML — `kbd br img p align=center
  details table div sup svg`).
**Tests:** table-driven sanitiser cases incl. a document containing `<script>`, `<img onerror>`, `<meta refresh>`,
`<base href>`, `<a href="javascript:…">`; protocol handler: traversal, UNC, symlink out, huge file, missing file.

### T1.5 Persisting UI state from JS
`app.py` exposes setters the JS calls to save prefs (style, font, zoom, fit, sidebar, widths, panes, expanded…). Port them
as bridge methods writing through `config::save_prefs` (atomic, preserves unknown keys; debounce is JS-side already).
Rust additionally saves on exit.

---

## 2. Markdown → HTML (Rust side, `markdown_render.rs`)

The webview does layout, fonts, zoom, find, selection and print-quality text. What remains is making the **HTML
identical to Python-Markdown's** (`extra, toc, sane_lists, admonition, codehilite` + the mermaid preprocessor) so the
ported CSS/JS apply unchanged.

**Golden tests (do this first, it proves everything below):** with the Python venv, render each `samples/*.md` and the
`tests/` inputs through `md_view.markdown_render` and store `tests/golden/<name>.html`; the Rust test renders the same
source and compares after a small normaliser (whitespace between tags, attribute order, self-closing style). Keep the
generator script in `tests/golden/README` as a command line, not as a Python file in this repo unless it is trivially
small. Where Rust deliberately differs (document in PARITY.md), list the exception in the test.

### T2.1 Parser options and dialect differences
- Disable `ENABLE_SMART_PUNCTUATION` (`Options::all()` turns it on; Python has no smarty) and strikethrough
  (`~~x~~` stays literal — demo.md says so); no bare-URL autolinks (`<https://x>` and `[t](u)` only); no `==mark==`;
  no GitHub alerts (`> [!NOTE]` stays a blockquote).
- Enable tables (alignment via `style="text-align:…"` as Python-Markdown emits — check exact markup), footnotes,
  definition lists, heading attributes, task lists (T2.7).
- Hard break = two trailing spaces; HTML comments produce nothing.
**Test:** table-driven `md → html` per bullet.

### T2.2 Heading ids and permalinks
Python-Markdown `toc` slug: NFKD → ASCII fold, lower, strip chars other than word/space/`-`, whitespace → `-`, collapse
`-`; duplicates `_1`, `_2`…; explicit `{#id}` wins. Emit `<hN id="…">text<a class="headerlink" href="#id" title="…">¶</a></hN>`
exactly as Python does (read `markdown_render.py` toc config: `permalink` char/title). Current code invents `heading-N`,
which breaks `[x](#mermaid-inline)` — fix. (Anchor scrolling itself is JS.)

### T2.3 Code blocks and highlighting
- Markup = codehilite: `<div class="codehilite"><pre><span></span><code>…</code></pre></div>`, highlight **only when a
  language is given** (`guess_lang: False`); info forms ```` ```python ````, ```` ```{.python} ````, `~~~`, extra words
  ignored; unlabeled/indented blocks stay plain in the same container.
- Highlighter: Pygments cannot run here. Use `syntect` (class-based output, `ClassedHTMLGenerator`) **or** `two-face`
  for broader syntaxes (check licences incl. bundled syntaxes) and generate per-style CSS from themes that approximate
  Pygments `friendly` (light), `github-dark` (dark), `github-light` (github/github-ext) — `config.py:49-54`. Read the
  colours from the venv (`pygments.styles.get_style_by_name(..).styles`) and build the theme in code (no theme files
  unless recorded in ATTRIBUTION.md). Required languages: json, yaml, toml, ini, bash/sh/powershell, rust, python,
  js/ts, html/xml/css, sql, diff, c/cpp/java/go/csharp, markdown (missing ones → `assets/` syntaxes + ATTRIBUTION).
- Caps: lines > 100 kB are emitted unhighlighted; whole block > 1 MB unhighlighted (layout/time bound).
**Tests:** one fixture per language above produces ≥1 token span; unlabeled block has none; `<`/`&` always escaped.

### T2.4 Tables, lists, quotes, inline
Match Python-Markdown's markup: `<table><thead><tr><th>…`, column alignment, `sane_lists` (a list type change starts a
new list; no lazy renumbering surprises), nested lists via 4-space indent rules (Python-Markdown requires **4 spaces**
for nested content — verify behaviour on `samples/` and port the difference, e.g. a 2-space nested bullet is *not*
nested in Python-Markdown), loose vs tight `<li><p>`, hard wraps, escaped chars. This is where golden tests earn their
keep.

### T2.5 Admonitions, definition lists, footnotes, abbr, attr_list, md_in_html
Pre-pass over source lines (like the mermaid preprocessor) or tree post-pass:
- `!!! type "Title"` + 4-space body → `<div class="admonition type"><p class="admonition-title">Title</p>…</div>`;
  default title = type capitalised; `!!! note ""` hides it; extra classes tolerated; `???` unsupported; nested blocks ok.
- `Term\n:   Definition` → `dl/dt/dd`; footnotes `[^1]` → `<sup id="fnref:1"><a class="footnote-ref" href="#fn:1">1</a></sup>` and a
  `<div class="footnote"><hr><ol>…<a class="footnote-backref" …>↩</a>` section, ordered by first reference;
  `*[HTML]: text` → `<abbr title>` on every whole-word occurrence; attr_list `{: .cls #id key=val }` on headings,
  paragraphs, list items, images (`width`/`height`), links; `<div markdown="1">` (low priority, last).
**Tests:** one fixture per extension from the Python-Markdown docs + golden files.

### T2.6 Task lists — match the Python quirk
Only list items whose rendered `<li>` **starts** with `[ ]`/`[x]`/`[X]` + whitespace become
`<input type="checkbox" disabled [checked]>` (regex `<li>(\s*)\[([ xX])\]\s+` from `markdown_render.py`), so tight items
only; loose items keep literal `[ ]`. Keep the quirk (default) and note it in PARITY.md.

### T2.7 Mermaid fences (port `markdown_render.py:17-87`)
Detect `` ```mermaid ``/`~~~mermaid` with ≤3 spaces indent, optional `{ .mermaid }`/`{mermaid}` wrapper; **not** inside
another fence or raw-HTML `pre/script/style/textarea/comment` blocks; closing fence = same char, ≥ opening length, ≤3
spaces indent, nothing else; unclosed runs to EOF; body never escaped/highlighted/smart-quoted (`-->` intact). Output
the same `<figure class="mermaid-figure"><pre class="mermaid">…</pre></figure>` (+ `data-src` copy) Python emits.
Port `tests/test_mermaid_fence.py` cases. (A fence inside a list item is a diagram in pulldown, code in Python — keep
the diagram, note in PARITY.md.)

### T2.8 Raw HTML
Passes through (the browser renders it) **after** the sanitiser of T1.4. Nothing else to implement; add regression tests
for the README-style snippets (`<p align="center">`, `<details>`, `<kbd>`, inline `<svg>`, `<img width=…>`).

### T2.9 Images in documents
Handled by the browser + custom protocol (T1.4): relative paths, percent-decoding, `file:` URLs, `https:`, `data:`.
Rust work: rewrite `src` attributes of relative/`file:` images to the protocol URL (or whatever `documents.py` does) and
refuse network paths (`\\host\x`); SVG/GIF/APNG/WebP animation, EXIF orientation and HiDPI come free.
**Test:** rewrite table: relative, `../x`, spaces/`%20`, `#`/`?` in names, drive path, UNC (refused), `data:`, `https:`.

---

## 3. Document kinds (`documents.py`)

Rust produces the **HTML payload and metadata** Python produces for each kind (`DocumentView`-like struct: `kind`, `title`,
`subtitle`, `html`, `dims`, `notes`), handed to JS through the bridge.

### T3.1 Markdown / plain text
Markdown via T2; plain text/unknown = `<pre><code>` verbatim in the doc column (read through `read_text`: BOM/UTF-16/
cp1252/latin-1 fallbacks, 5 MB cap + subtitle "first 5 MB of N MB"). Extension tables in `config.rs` already match.

### T3.2 CSV / TSV
Wire the existing `documents.rs` port (delimiter sniffing, quote-aware parse, 5 000-row cap + note "Showing the first
5,000 rows.", info line `{rows:,} rows × {cols} columns · delimiter …`, per-column colour classes `csv-0..9`, alignment
by padding to the column's max char count except the last column). Fix `csv_align` key/default (section 0 bug list). Toggle re-renders
the tab and keeps the scroll (JS restores scroll — see T4.1). Tests exist; extend for the 5 000 cap and padding.

### T3.3 Mermaid files and mermaid.js — `assets.rs`
- `.mmd/.mermaid` → the same figure markup in `mode-mermaid`. mermaid.js stays pinned + SHA-256-checked
  (`mermaid_assets.py`): `find_mermaid()` order (user cache, then bundled/app dir, else CDN fallback in the page as
  `page.build_page` does), `--fetch-assets [--force]` download with timeout and size cap into the user cache, `quiet`
  background fetch at launch when a mermaid document is open and no local copy exists, `mermaid_arrived()` repaints a
  page the CDN failed. Read the file, copy the pinned version/URL/hash (do not invent), verify hash before use.
  Network code: `ureq` is already a dependency; https only; redirect cap; never on the UI thread.
- Gantt/theme/zoom/pan logic lives in the JS (`viewer_js.py:967`, `1129-1153`) — ported with it.
- `--no-mermaid` → page flag; source shown as text exactly as Python.
**Tests:** SHA mismatch rejected, cache hit, fetch failure leaves no partial file (atomic rename), flag plumbing.

### T3.4 Images and SVG
`mode-image`: Python (read `documents.py`/`viewer_js.py`) decides what to send (data URI vs file URL; dimensions;
SVG natural size from `svg_dimensions`; subtitle = `human_size`; decode-failure page "Cannot display this image").
Rust: `image` (header-only dimension read, capped), SVG dims via the existing `documents.rs`, `.svgz` gunzip with a size
cap (`flate2`), EXIF orientation dims swap, 0-byte/truncated file → the error payload, never a panic. Serve bytes
through the custom protocol (T1.4) rather than base64 for big files. Fit/zoom/pan/checkerboard are CSS/JS.

### T3.5 Welcome and error pages (`page.py:267-308`)
Port the Start page ("Nothing open", hint line with `kbd` chips), "File not found", "That is a folder", "Cannot read
this file" (OS error), "Failed to render" (`TypeName: message`), each with its button. A bad document never takes the
viewer down: catch with `Result`, no `catch_unwind`. **With no path argument open the Start tab** (remove the README
fallback).

---

## 4. Application state and navigation (`app.py`) — `src/viewer.rs`, `tabs.rs`

### T4.1 Tab model — rewrite `tabs.rs`
`Tab { path: Option<PathBuf>, history, forward, scroll: f32 (fraction) }` (all from `app.py:311-402`):
- Paths canonicalised (`dunce::canonicalize`, fall back to the input) — one file = one tab however spelled.
- `open_tab(path)`: existing tab → focus it; else only an empty Start tab → reuse; else **insert after the active tab**.
- `close_tab(i)`: last tab → close the window; else remove, then `if active > i || active >= len { active = max(0,
  active-1) }`; forget mtime/stale state of paths no longer open.
- `next/prev` wrap; Ctrl+1…9 select n−1 (out of range ignored). `show(path)` pushes current onto `history`, clears
  `forward`, scroll 0; `back/forward` move between stacks; Back disabled with empty history; **Forward has no button**.
- The JS saves the active tab's scroll before any switch/refresh/toggle and restores after render (as Python): keep that
  contract in the bridge (`save_scroll` / returned `scroll`).
- Window title `"{name} - md-view"` (+ ` [n]` with several tabs); `"md-view"` for Start; update on every change.
**Tests:** port the semantics (current test covers a trivial lifecycle; its global history is wrong).

### T4.2 Document cache and async rendering
Cache `(canonical path, mtime, csv_align)` → payload, max 32 (evict oldest). Reload (F5/button) invalidates that path and
keeps scroll. Tab switch never re-parses. Reading, parsing and highlighting run on a worker thread; the UI thread only
evaluates the resulting script. A 5 MB markdown file must not freeze the window (JS shows its loading state — check how
Python signals it).

### T4.3 File watching (`app.py:482-515`, `tests/test_watcher.py`)
Poll every 0.7 s on a thread (`--no-watch` off). Per path (deduped across tabs) remember mtime at paint; on change wait
150 ms, require stable mtime, update, invalidate cache; **active tab → refresh with scroll kept; background tab → mark
stale** (JS draws the dot on the tab and on the open-documents row; cleared and re-read when selected). Deleted/
unreadable: no crash, no loop. Existing `watcher.rs` is the base. Port `test_watcher.py` with a temp dir.

### T4.4 Links (`app.py:432-461`) — `links.rs` + bridge `open_link`
JS decides `#fragment` (scroll) vs the rest and calls Rust for the rest. Rust classification:
- `http/https/ftp/mailto` → default browser/mail (`open` crate).
- everything else → `open_path`: resolve against the document's folder (`path_from_href`; fragment stripped; `file:` incl.
  `file://host/share` → UNC). Order: **1.** network/UNC path → confirmation *before any filesystem access* ("This link
  reads from another computer on the network.\nWindows may send your sign-in to it.\n\n{path}\n\nOpen it?"; No → nothing;
  test that no `stat` happens before consent). **2.** directory → OS file manager, no prompt (macOS: a directory with a
  suffix such as `.app` counts as a program → ask). **3.** viewable extension → show in the **current tab** (history).
  **4.** otherwise ask every time: "md-view cannot show {name}.\n\nOpen it with its default app?\n\n{path}".
- `javascript:` and `data:` hrefs: refuse silently (no prompt). Ctrl/middle-click never open a tab.
- Dialogs through `rfd::MessageDialog` on a worker thread (the event loop must not block), result back via `UiEvent`.
**Tests:** port `tests/test_document_urls.py` and the link cases of `test_core.py`; existing `links.rs` tests stay.

### T4.5 Sidebar model — `trees.rs` (new; port `trees.py`, `tests/test_fs_roots.py`)
JS renders the sidebar (`viewer_js.py:416-747`); Rust produces the JSON trees and answers lazily.
- **Open documents** (`build_doc_tree`, `trees.py:225-309`): one root per drive/anchor group, nested dirs only where an
  open document lives, compact single-child chains joined with the OS separator (never the root), dirs first then
  case-insensitive sort, collapse state keyed by canonical path (cap 200) applied *after* compaction.
- **Computer**: roots in order — anchor `"{name} (documents)"` (folder common to the documents open **at start-up**, fixed
  for the session, never recomputed), `Home`, `Desktop`, `Documents`, `Downloads` (if they exist), then drives (`C:\`…)
  or `/`; dedupe by lower-cased resolved path. **Do not probe drive letters synchronously** (a dead network drive blocks
  for the SMB timeout): enumerate on a worker with a timeout per drive and push results as they arrive
  (`GetLogicalDrives` needs `unsafe` → use a safe crate or per-drive probing threads; flag under rule 10 if neither is OK).
- Node identity = root id + `\x1f` + path; expanded keys persisted (max 400, drop keys lacking the separator).
- Listing: sub-directories (not symlinked dirs) + files with a viewable extension; skip dot-names and (Windows)
  HIDDEN/SYSTEM attributes (`std::os::windows::fs::MetadataExt::file_attributes`, safe); dirs first, case-insensitive;
  cap 500 + "… N more"; depth cap 24; per-dir cache keyed by directory mtime (128); unreadable/empty markers; **lazy on
  worker, never per frame** (today's sidebar hits the disk every frame).
- `open_from_tree(path)`: ignore dirs/missing/non-viewable; open in a new tab (focus if existing).
- Reveal (`◉`): expand all ancestors of the active document under every root containing it.
**Tests:** port `test_fs_roots.py`; hidden filtering; the 500 cap; key scoping; compaction; multiple drives.

### T4.6 File dialog and window commands
`pick_file(new_tab)` through `rfd` (non-blocking, on a thread): filters "Viewable files (md markdown mmd mermaid svg png jpg
jpeg gif webp bmp)", "Markdown", "Mermaid", "Images (… ico svg)", "All files"; start folder = current document's folder;
multi-select; open each in a tab if `new_tab` or >1 chosen or a document is already open, else show in the current Start
tab. Also bridge methods Python has for window control: fullscreen toggle, close window (last tab), focus.

---

## 5. Interaction (all JS — verify, do not re-implement)

Everything in this section is **already specified by porting `viewer_js.py`/`styles.py` verbatim** (T1.2). It is listed
so the verifier knows what to check in T7.1; none of it needs Rust except where noted:
- Zoom (reflow in light/dark/github, magnify in github-ext, Ctrl+wheel anchor, steps, toast, persisted zoom — Rust only
  persists and **loads it at start**, `--zoom` overrides, clamp `[0.25, 5.0]`).
- Fit mode (images/mermaid), double-click fit↔100 %, pan, grab cursor, Space scroll, checkerboard.
- Find bar (Ctrl+F, F3, counts, highlight colours, 5 000 cap, 90 ms debounce, survives refresh/tab switch).
- Toolbar, tab strip (hidden for one tab), menus (Font/Style, arrow-key navigation), toasts, shortcuts table
  (`viewer_js.py:354-413`; `Ctrl` = `Cmd` on macOS), sidebar panes/resize/double-click reset, permalinks, task checkboxes,
  abbr tooltips, anchor scrolling, text selection/copy.
- Rust-handled shortcut leftovers: `Ctrl+O/T` → T4.6, `Ctrl+W` close, `F11` fullscreen, `F5` reload → bridge calls.
  Check that WebView2's own accelerators do not interfere: **disable** browser accelerator keys (F5/Ctrl+R reload of the
  page, Ctrl+P, Ctrl+U, F12 unless `--debug`, Ctrl+scroll zoom, pinch zoom) so only the app's shortcuts act
  (`with_browser_accelerator_keys(false)` where the API offers it; WebView2 settings otherwise), and make sure
  `Ctrl+wheel` zoom is the app's, not the browser's.

---

## 6. Process-level features

### T6.1 CLI (`cli.py`) — extend `cli.rs`
Options: `file...`; `--zoom F`; mutually exclusive `--style {light,dark,github,github-ext}` | `--dark` | `--light` |
`--github` | `--github-ext` (conflict → usage error, exit 2); `--font {system,sans,serif,mono}`; `--no-watch`;
`--no-mermaid`; `--register`; `--unregister`; `--fetch-assets` [+ `--force`]; `--new-window`; `--debug`; `--version`
→ `md-view {version}`; `--help` with description and shortcuts epilog (`cli.py:19-24`). Flow in `main` (port exactly,
`cli.py:69-179`): register/unregister/fetch → prefs (style via `resolve_style`, font `args.font || prefs.font ||
system`, zoom `args.zoom || prefs.zoom || 1.0` clamped) → resolve paths (`~` expanded, canonicalised; **missing path →
`md-view: no such file: {path}` on stderr, exit 1**; a directory is allowed → error page) → single-instance hand-off
(T6.2) → background mermaid fetch if needed → window. **All** file arguments become tabs (today only the first).
- **D3 (decided: do what is needed).** Release Windows builds use `#![cfg_attr(all(windows, not(debug_assertions)),
  windows_subsystem = "windows")]` so double-clicking an associated file shows no console flash (Python uses `pythonw`).
  That loses stdout/stderr; under `forbid(unsafe_code)` `AttachConsole` is unavailable. So in that build mode print
  `--help`, `--version`, usage errors and "no such file" through `rfd::MessageDialog` instead; debug builds and
  non-Windows keep plain stdout/stderr. Put the choice behind one `fn emit(kind, text)` so it is unit-testable. If the
  person later wants real console output from the release exe, the alternative is a second console-subsystem binary
  (`md-view-cli`) sharing the library — mention it, do not build it unasked.
**Tests:** extend `cli.rs` for every option, exclusivity, exit codes, `~` expansion.

### T6.2 Single instance (`single_instance.py`, `tests/test_single_instance.py`) — `src/instance.rs`
- Lock: per-user `instance.lock` in the data dir, exclusive non-blocking (`File::try_lock` stable from Rust 1.89, else
  `fs2`/`fd-lock` — check licence); held for the window's lifetime; lock failure for any reason other than "held by
  someone else" ⇒ continue without it (never wait forever).
- Server: `127.0.0.1:0`, random token (`getrandom`), writes `instance.json` `{port, token, pid}`; accept loop on a
  thread; one JSON `{token, paths}`; wrong token → `denied`; drop non-existent paths; reply **before** opening: `ok`
  (≥1 path) or `empty`; then `UiEvent::OpenPaths`; each path → `open_tab`; bring the window forward **without changing
  size/position or un-maximising** (`set_focus`, un-minimise only if minimised). 5 s socket timeout, 64 kB read cap. On
  exit remove `instance.json` only if its pid is ours.
- Client loop (port `cli.py:103-124`): hand-off (2 s timeout; true on reply `ok`); if we own the lock → start a window;
  else drop vanished paths (print message, exit 1 if none left), sleep 0.2 s, retry the lock.
- Listener failure → warn on stderr, release the lock, continue without single-instance.
**Tests:** port `test_single_instance.py` (token, ok/empty/denied, stale record, lock contention), loopback only.

### T6.3 Windows file associations (`windows_assoc.py`) — rewrite `association.rs`
HKCU only, no admin. Behaviour (read the file above; it is short):
- ProgIDs `md-view.markdown` ("Markdown Document", `.md .markdown .mdown .mkd .mkdn .mdtext` — take the list from
  `config.MARKDOWN_EXTS`) and `md-view.mermaid` ("Mermaid Diagram", `.mmd .mermaid`): `(Default)` + `FriendlyTypeName` =
  label, `DefaultIcon` = `"{exe}",0`, `shell\open` default = `View with md-view`, `shell\open\command` = `"{exe}" "%1"`
  (exe = `current_exe()`; no `pythonw`).
- Per ext: `Software\Classes\{ext}` default = ProgID and `…\OpenWithProgids` value `{ProgID}` (REG_NONE, empty).
- Context verb `md-view.open` under `Software\Classes\SystemFileAssociations\{ext}\shell\` for markdown ∪ mermaid ∪
  images (`IMAGE_EXTS`, includes svg): `(Default)` "View with md-view", `Icon`, `command` — **defaults of image/svg
  extensions are left alone**.
- Shell notify (`SHChangeNotify(SHCNE_ASSOCCHANGED)`): needs `unsafe`/FFI. Look for a safe wrapper crate; otherwise
  document "sign out/restart Explorer" in the printed hint and **ask the person** (rule 10) rather than adding `unsafe`.
- Messages: `Registered md-view for: …`, `Right-click 'View with md-view' added for: …`, `Command: …`, blank line, the
  UserChoice hint (`windows_assoc.py:73-75`). Non-Windows: stderr "--register currently supports Windows only." + the
  Linux/macOS hint, exit 2.
- `--unregister`: delete ProgID trees; reset an ext default **only if it still equals our ProgID**; remove our
  `OpenWithProgids` value; delete verb keys; notify; print `Removed: …` or `nothing was registered`.
- Registry access: `winreg` crate (MIT) behind a small trait so tests use an in-memory fake. **No test may touch the
  real registry.** Embed an original `.ico` + version resource (`winresource`, check licence; ATTRIBUTION.md) and use it
  as the window icon.
**Tests:** fake-registry register/unregister round trip, quoting of paths with spaces, default-left-alone, idempotence.

### T6.4 Preferences — `config.rs`
Same file as Python (`%LOCALAPPDATA%\md-view\prefs.json`, XDG/macOS equivalents) and **same keys**: `style`,
`style_default` (**always written**, `"github-ext"`), `zoom`, `fit`, `font`, `csv_align` (default false), `sidebar`,
`sidebar_width`, `docs_height`, `panes{docs,files}`, `expanded`, `doc_collapsed`; preserve unknown keys; atomic write
(exists). Python does not persist window geometry — don't either.

---

## 7. Verification, polish, release

### T7.1 Side-by-side visual parity (do it, attach evidence in the PR)
With the page identical, differences should be only the engine. Run Python
`E:\dev\perso\py-md-view\.venv\Scripts\python.exe md-view.py <file> --new-window --style <s>` and Rust
`cargo run -- <file> --new-window --style <s>` at 1100×820 / 100 %. Capture (Win+Shift+S or `PrintWindow`) for
`{light, dark, github, github-ext} × {samples/demo.md, samples/flow.mmd, samples/sketch.svg, samples/table.csv, a PNG with
alpha, a 5000×3000 JPEG, the Start page, an error page}` plus: sidebar with 3 tabs in 2 folders, find with hits, 200 %
zoom in github-ext vs light, Font and Style menus open, stale-tab dot, long table in github-ext, admonition/footnote/
def-list document, 5 000-row aligned CSV. Any layout/colour difference is a bug in the port (HTML, CSS or bridge), not
tolerance. Keep screenshots out of the repo.

### T7.2 Performance and robustness
Window visible quickly (<300 ms to first paint for a small `.md`; webview creation is the floor — measure); 5 MB markdown
renders off-thread; no per-frame/per-poll disk I/O beyond the 0.7 s mtime poll; idle CPU ≈ 0. Robustness tests (Rust side):
invalid UTF-8, 0-byte files, binary renamed `.md`, 10 MB single line, 10 000-deep nested list/quote/HTML (bound recursion,
Rust rule 1), 1 000 000 emphasis markers, paths with Unicode/spaces/`#`/`%`, UNC, dangling symlink, directory as file,
file deleted while open, malformed IPC messages.

### T7.3 Docs and bookkeeping
Recreate `PARITY.md`; update this crate's `README.md` (install/run/register, shortcuts identical to Python's, requirements:
WebView2 runtime on Windows / WebKitGTK on Linux, limitations: highlighter token differences vs Pygments); `ATTRIBUTION.md`
for every asset/icon/syntax/theme; delete the dead modules of section 0; remove tracked `scratchpad/pr-*.md` drafts; keep
`graphify-out/` out of git (`.gitignore`).

### T7.4 Release (ask the person before publishing — rule 10)
`cargo build --release` → single `md-view.exe` (static CRT `-C target-feature=+crt-static`, embedded icon + version
resource, `windows_subsystem` per T6.1), tested on a clean Windows machine **without** extra runtimes; macOS/Linux build
sanity (Linux: `webkit2gtk-4.1`, `libgtk-3` packages documented). CI is a separate PR (rule 12).

---

## 8. Suggested order (each bullet = one or more small PRs)

1. T1.0 (AGENTS.md/PLAN.md switch) → T7.3 `PARITY.md` → one-line bug fixes from section 0 (`csv_align`, `style_default`, zoom load,
   registry-writing test removed) and deletion of egui code.
2. T1.1 host skeleton (window + blank page) → T1.2 page assembly → T1.3 bridge → T1.4 protocol/CSP/sanitiser → T3.5
   Start/error pages → T4.1 tabs + title (**first usable app**: opens a document in a styled page).
3. T4.2 cache/async → T3.1 text → T2.1…T2.9 (golden tests first) → T3.2 CSV → T3.4 images/SVG → T3.3 mermaid.
4. T4.5 sidebar model → T4.4 links → T4.6 dialogs/window commands → section 5 verification of the JS features.
5. T4.3 watcher → T6.1 CLI → T6.2 single instance → T6.3 associations → T6.4 prefs → T7.1/T7.2 → T7.4.
6. section 9. Ponytail audit — 2026-11-28 : Must fix  → Should fix → Nice to have
---

## 9. Ponytail audit — 2026-11-28

**What this repo does:** A desktop viewer for Markdown, Mermaid, CSV, SVG and images, built in Rust with egui. It reads
local files, renders them in tabs with find, zoom, a sidebar file tree, and style switching. It is the Rust port of
py-md-view.

**Assumed load:** single user, single process, local desktop.

### Must fix

**1. `assets.rs` is a full duplicate of the Mermaid CDN download code** (`src/assets.rs`, `src/mermaid_render.rs`)
- **What this is:** Both files contain identical code: `sha256_hex`, `verify_mermaid_script`, `fetch_mermaid_script`,
  `ensure_mermaid_script`. `mermaid_render.rs` lost its original rendering function and now holds a copy of the download
  logic. Both are declared in `lib.rs`. Neither is imported by any non-test code.
- **Problem:** Fixes to one never reach the other. The render function (`render_mermaid`) that `mermaid_render.rs`
  originally held is gone, replaced by the CDN code. The module name no longer matches its content.
- **Fix:** Keep the CDN/SHA-256 logic in `assets.rs` only, restore `render_mermaid` in `mermaid_render.rs` (or delete it
  — section 0 above marks it for deletion with the egui switch). Delete the duplicate.
- **If we skip it:** Two copies diverge silently; a module's doc comment lies about its purpose.

**2. `render_markdown`, `render_mermaid`, `render_delimited` are never called from the app** (`src/app.rs:94-127`)
- **What this is:** The app reads raw file text and shows it in a `TextEdit::multiline` widget. For Markdown it does
  **not** call `render_markdown` — it shows raw source. The same applies to CSV (plain-text summary instead of
  `render_delimited`) and mermaid files.
- **Problem:** The markdown rendering module produces HTML (TOC, syntax highlighting, mermaid blocks, task lists, heading
  IDs) — nothing consumes it. The viewer shows raw text instead of rendered content, which is its core purpose.
- **Fix:** This is a known gap (section 0 above says "the window shows none of the real work"). The wry/WebView rewrite
  (T1–T3) will wire these in. Until then the functions are tested but dead.
- **If we skip it:** The viewer is a text editor, not a document viewer.

**3. `#[allow(clippy::panic)]` on regex compilation in non-test code** (`src/markdown_render.rs:17-34`)
- **What this is:** Four `LazyLock` regex initialisers use `#[allow(clippy::panic)]` and call
  `.unwrap_or_else(|e| panic!(...))`. The crate root denies `clippy::panic` in non-test code (Rust rule 1).
- **Problem:** The allows bypass the crate's own safety rule. The pattern used elsewhere (`LazyLock<Option<Regex>>` with
  `.ok()` in `documents.rs`) avoids panics and handles the impossible error gracefully.
- **Fix:** Change each to `LazyLock<Option<Regex>>` + `.ok()`. Callers already handle `None` by falling through.
- **If we skip it:** The clippy deny is silently bypassed; a habit of `#[allow(clippy::panic)]` spreads.

**4. `env::home_dir()` is deprecated** (`src/config.rs:93`)
- **What this is:** `home()` calls `std::env::home_dir()`, deprecated since Rust 1.29 because it returns an incorrect
  result on Windows when `HOME` is set (which Rust toolchains and Git do set).
- **Problem:** Clippy warns on every build. On Windows with `HOME` set, `data_dir()` may put preferences and assets in
  the wrong directory.
- **Fix:** Replace with the `USERPROFILE`/`HOME` lookup that `get_filesystem_roots` already does correctly:
  `env::var_os("USERPROFILE").or_else(|| env::var_os("HOME")).map(PathBuf::from).unwrap_or_default()`.
- **If we skip it:** Preferences may land in the wrong folder on some Windows setups; clippy warns.

**5. `association.rs` test writes the real Windows registry** (`src/association.rs:52-55`)
- **What this is:** `test_register_association_no_panic` calls `register_file_associations`, which shells out to
  `reg.exe add … /f` on Windows. The test runs on every `cargo test`.
- **Problem:** Every test run on Windows writes `HKCU\Software\Classes\{.txt,.csv,.svg,…}` keys. It silently changes
  file associations on the developer's machine and leaves behind stale ProgIDs.
- **Fix:** Gate the test behind `#[cfg(not(windows))]` or use a fake / dry-run flag. Section 0 already flags this for
  rewrite (T6.3); until then, stop the damage.
- **If we skip it:** Every `cargo test` on Windows changes file associations.

### Should fix

**6. `validate_readonly_content` is dead code** (`src/security.rs`)
- **What this is:** A security check that scans HTML for `<script` and `javascript:`. Never called outside tests.
- **Problem:** The app shows raw text, so the check is not needed today. When HTML rendering lands (webview), this must
  be wired in — but dead code is easy to forget. Section 0 says "keep and use" for the webview rewrite.
- **Fix:** Add a `shortcut:` comment saying when to wire it in, so a reader knows it is staged, not forgotten. Or delete
  until the webview path exists.
- **If we skip it:** When HTML rendering lands, a developer may not notice this check exists and skip it.

**7. The sidebar probes drives and reads directories on every frame** (`src/sidebar.rs:33-38`, `src/app.rs:198-203`)
- **What this is:** `get_filesystem_roots()` probes drives C: through Z: with `is_dir()`. `render_tree_entry` calls
  `list_directory` with filesystem reads for every expanded directory. Both run inside egui's `update()` — every frame.
- **Problem:** On Windows, a dead network drive blocks the call for the SMB timeout (seconds). A directory with 10 000
  files is read 60 times per second. The app freezes or stutters.
- **Fix:** Cache the root list and directory listings; refresh only on user action (toggle, F5). Section 0 marks the egui
  sidebar for deletion, but until then the per-frame I/O is a real problem.
- **If we skip it:** The app hangs when a mapped network drive is unreachable, or when a large directory is expanded.

**8. History list grows without bound** (`src/tabs.rs:64-67`)
- **What this is:** Every `open_tab` call pushes the path onto `self.history`. No cap.
- **Problem:** A user who opens thousands of files accumulates a growing `Vec`. The house rule says "bound allocations."
- **Fix:** Cap at a reasonable size (e.g. 200). When it exceeds the cap, drop the oldest entries.
- **If we skip it:** Unlikely to matter in practice, but violates the project's own allocation-bounding rule.

**9. `find_matches` returns wrong byte ranges for multi-byte characters** (`src/find.rs:14-27`)
- **What this is:** `find_matches` lowercases both text and query, then searches the lowered text. The returned offsets
  (`start`/`end`) are byte positions into `text_lower`, not into the original `text`.
- **Problem:** `to_lowercase()` can change byte length: Turkish İ (2 bytes) lowercases to "i̇" (3 bytes). A caller
  slicing the original text with these offsets gets wrong boundaries or panics. Today only `.len()` is used (match
  count), so it does not crash — but it will when highlighting is added.
- **Fix:** Section 0 says "delete `find.rs` — find becomes JS." Until then, document that the offsets are into the
  lowered string, or return character offsets.
- **If we skip it:** Safe today; will break when match highlighting is wired in.

**10. Large images can exhaust memory** (`src/app.rs:155-172`)
- **What this is:** `image::open` fully decodes the image into an RGBA buffer and uploads it to GPU memory. No size
  check.
- **Problem:** A 100 MP photo (e.g. 10 000 × 10 000) expands to ~400 MB of RGBA data. On re-visit to the tab it
  decodes again (texture is dropped on tab switch, line 139).
- **Fix:** Check dimensions before loading: `if width * height > MAX_PIXELS { downsample }`. Or switch to streaming
  decoding. Section 0 marks the egui image path for deletion (webview handles images), so a short-term guard is enough.
- **If we skip it:** Opening a large photo silently exhausts memory. The app terminates.

### Nice to have

**11. `save_preferences` writes to disk on every scroll tick** (`src/app.rs:233-241`)
- **What this is:** Ctrl+scroll fires zoom_in/zoom_out and immediately writes prefs.json (serialize + write + rename).
- **Problem:** A fast scroll wheel fires dozens of events per second, each writing a file.
- **Fix:** Set a dirty flag, flush after 500 ms or on window close.
- **If we skip it:** Extra disk writes; not harmful, just noisy.

**12. `mermaid_block` in `markdown_render.rs` duplicates `render_mermaid` in `mermaid_render.rs`**
(`src/markdown_render.rs:163-169`, `src/mermaid_render.rs:7-12`)
- **What this is:** Both produce the same `<div class="mermaid-figure"><pre class="mermaid" …>` HTML.
- **Problem:** Two places to update when the mermaid HTML format changes.
- **Fix:** One function, one call site. But since finding 1 says `mermaid_render.rs` currently holds the wrong code, fix
  that first.
- **If we skip it:** Two implementations of the same output diverge silently.

**13. Several public functions have no callers outside tests**
- **What this is:** `style_bg`, `resolve_csv_aligned`, `render_delimited`, `cut_note`, `svg_dimensions`, `open_path`,
  `classify_href`, `ensure_mermaid_script`, `register_file_associations`, `render_markdown`, `is_image_ext`. Tested but
  never used by the binary.
- **Problem:** These are staged for the webview rewrite (section 0: "keep and use"). Without a marker, `cargo clippy`
  warns and a new contributor may delete working code.
- **Fix:** Add `shortcut:` comments or `#[allow(dead_code)]` with a note naming the task that wires each one in.
- **If we skip it:** Clippy dead-code warnings; risk of accidental deletion.

---

**Verdict:** The library code is well-tested and the security-critical paths (symlink resolution, percent decoding, file
reading, CSV parsing) are solid. The app shell does not use any of it — it shows raw text instead of rendered documents.
The wry/WebView rewrite (section 0–8 above) is the path forward. Fix the duplicate `assets.rs` (1), the `#[allow]`
panics (3), the deprecated `home_dir` (4), and the registry-writing test (5) first; those are quick and independent of
the rewrite.

**Lean:** −1 file (`assets.rs` duplicate), ~30 lines removable from the duplicate mermaid rendering. No dependencies to
drop (section 0 lists `eframe`/`egui`/`syntect`/`image` for removal with the UI switch, but that is a rewrite, not a
trim).

**Not checked:** `graphify-out/`, `scratchpad/`, the deleted `PARITY.md`/`tasks/` files, runtime performance profiling,
the `ureq` network call (only fires when mermaid is fetched — not normal use). I did not run `cargo test` or the app —
code-only read.
