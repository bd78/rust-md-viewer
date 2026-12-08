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
`ATTRIBUTION.md`, `PARITY.md` updated (one line per README
feature with state + PR number). The ported CSS/JS is the author's own code (rule: "may be ported freely").

---

## Status — 2026-12-08, checked against `main` after PR #91 (read this first)

Every task is done, accepted by the person, or recorded as not possible. None is partial: the Markdown
differences from Python-Markdown that were accepted as they are on 2026-12-08 (section 11, "Still open"). `PARITY.md` has the feature-by-feature state.

| Task | State | PR |
|------|-------|----|
| T1.0 recorded decision | done | |
| T1.1 window host | done | #34, #35, #52 |
| T1.2 page assembly | done | #36, #46, #49 |
| T1.3 bridge | done | #36, #47, #48, #52 |
| T1.4 protocol / CSP | done | #36, #52, #76 |
| T1.5 saving UI state | done | #36 |
| T2 golden tests | done | #51 |
| T2.1 dialect | done | options #38; tests #72, #74 |
| T2.2 heading ids | done | #50, #52, #62, #69, #80; `#` lines #79, #83, #85, #89; `- #a` then `    #b` accepted as it is (2026-12-08) |
| T2.3 code highlighting | done, approximate colours accepted | #49; accepted #84 |
| T2.4 tables, lists, inline | done | #38, #51, #52, #87, #91; decisions #88; list differences accepted as they are (2026-12-08) |
| T2.5 extensions | done | #38, #51, #52, #75, #77, #80, #83, #86, span content #100; admonitions in tight items accepted as they are (2026-12-08); span-mode differences listed in section 2 |
| T2.6 task lists | done | #51 |
| T2.7 mermaid fences | done | #46, #52 |
| T2.8 raw HTML | done | #36, #38; raw block end #90, #94 |
| T2.9 images in documents | done | #36, #52 |
| T3.1 text, T3.2 CSV, T3.5 start/error pages | done | #36, #39, #40 |
| T3.3 mermaid | done | #46, #52 |
| T3.4 images / SVG | done | #39, #52; rotated-JPEG check not needed (#82) |
| T4.1 tabs | done | #47, #48 |
| T4.2 cache / async | done | #51, #52, #78 |
| T4.3 file watching | done | #51 |
| T4.4 links | done | #41, #52 |
| T4.5 sidebar | done | #36, #52 |
| T4.6 dialogs / window | done | #36, #52 |
| T5 JS features | done | #36, #52 |
| T6.1 CLI | done | #45, #52, #83 |
| T6.2 single instance | done | #51 |
| T6.3 associations | done | #51, #52; Explorer notify not possible (needs `unsafe`), out of scope (#81) |
| T6.4 prefs | done | #36 |
| T7.1 visual parity | accepted without a run | #84 |
| T7.2 performance, robustness | partial: window and idle CPU measured (2026-12-08); first paint and 5 MB render not; stale-record fix #95 | robustness #52; accepted #81 |
| T7.3 docs | done | #51 |
| T7.4 release | accepted, tested by the person | CI build #37; accepted #81 |

Dead code: none known. `tabs.rs`, `watcher.rs`, `instance.rs`, `association.rs` and `assets.rs` are wired;
`links::classify_href`, `security::validate_readonly_content`, the TOC builder and the `image` crate were deleted
(PR #51, finding 15).

---

## 1. Foundations

### T1.0 Switch the project's recorded decision (docs-only PR, first)
**Status (2026-12-04):** done.

Update `AGENTS.md` ("UI stack: egui" → wry/tao/WebView2, with the trade-off line: pixel-identical to py-md-view
because the page is the same; needs the WebView2 runtime on Windows, WebKitGTK on Linux), `PLAN.md`, and any README
text. `CLAUDE.md` imports AGENTS.md. Standalone PR (rule 12 spirit: no code in it).

### T1.1 Dependencies and window host — `src/main.rs`, `src/host.rs`
**Status (2026-12-05):** done (PR #52). Window, sizes, background, devtools flag and F11 work. Icon drawn in code (`src/icon.rs`); web data in `<data dir>/WebView2` with private mode, as pywebview's default `private_mode=True`; context menu cancelled by an init script unless `--debug` (wry 0.49 always enables WebView2's); a failed web view reports the error with the WebView2 download link (a message box when there is no console). Python itself shows no link: pywebview falls back to MSHTML.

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
**Status (2026-12-05):** done (PR #36; code colours PR #49, mermaid `<script>` PR #46).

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
**Status (2026-12-05):** done. `go_back`/`go_forward` (PR #47), the scroll (PR #48), `mermaid_missing` and its repaint (PR #52).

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
**Status (2026-12-05):** done. Sanitiser and CSP checked case by case (`security::tests::hostile_document_html_is_neutralised`):
page.py has no sanitiser beyond the `<meta>` and `name=` rewrites and relies on the same CSP; the port also strips closed
`<script>` elements and adds `base-uri <our origin>` (`'none'` would refuse the page's own `<base>`, which comes first and
so already wins over a document's). Handlers, `javascript:` URLs and unclosed scripts stay in the HTML, inert under the
nonce CSP, as in Python. Remote images (also CSS `url()`) load from `https:`, as in Python.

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
**Status (2026-12-04):** done.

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
**Status (2026-12-05):** done in PR #51 (finding 13) with eleven original fixtures rather than `samples/`: six
match py-md-view's output, five hold the port's own output where it knowingly differs (listed in
`tests/golden/README`). Only whitespace between tags is normalised.

### T2.1 Parser options and dialect differences
**Status (2026-12-08):** done. Options (PR #38); table-driven test per bullet, `dialect_matches_python_markdown` (PR #72; tables, heading attributes and task lists PR #74).

- Disable `ENABLE_SMART_PUNCTUATION` (`Options::all()` turns it on; Python has no smarty) and strikethrough
  (`~~x~~` stays literal — demo.md says so); no bare-URL autolinks (`<https://x>` and `[t](u)` only); no `==mark==`;
  no GitHub alerts (`> [!NOTE]` stays a blockquote).
- Enable tables (alignment via `style="text-align:…"` as Python-Markdown emits — check exact markup), footnotes,
  definition lists, heading attributes, task lists (T2.7).
- Hard break = two trailing spaces; HTML comments produce nothing.
**Test:** table-driven `md → html` per bullet.

### T2.2 Heading ids and permalinks
**Status (2026-12-08):** done. Done (PR #50): Python-Markdown slugs, `_1`/`_2` duplicates, explicit `{#id}`, permalinks. `data-toc-label` is removed from headings as in Python (PR #52); with no table of contents, it has no other use. The TOC string was never used and is gone (finding 15). Inline code in ids (PR #62), class order (PR #69), attribute lists after emphasis (PR #80). Which lines are headings follows Python-Markdown: `#Heading` (PR #79), closing hashes and setext paragraphs (PR #83), `#` lines in block quotes and list items (PR #85), in definitions and footnote definitions (PR #89). Accepted as it is (2026-12-08): `- #a` then `    #b` (section 11).

Python-Markdown `toc` slug: NFKD → ASCII fold, lower, strip chars other than word/space/`-`, whitespace → `-`, collapse
`-`; duplicates `_1`, `_2`…; explicit `{#id}` wins. Emit `<hN id="…">text<a class="headerlink" href="#id" title="…">¶</a></hN>`
exactly as Python does (read `markdown_render.py` toc config: `permalink` char/title). Current code invents `heading-N`,
which breaks `[x](#mermaid-inline)` — fix. (Anchor scrolling itself is JS.)

### T2.3 Code blocks and highlighting
**Status (2026-12-08):** done (PR #49), with the colour difference accepted by the person (PR #84): code is coloured in every style from syntect's bundled themes, which approximate Pygments' colours; token classes differ (golden file `code-highlight`). Size caps done.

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
**Status (2026-12-08):** done; the decisions are recorded (PR #88) and the differences accepted as they are are in section 11, "Still open". Golden files `inline`, `tables` and `code-plain` (PR #51) match py-md-view except table `style` semicolons and `&quot;` in code. Nested-list indentation now follows Python-Markdown (PR #52, `lists.rs`, golden file `lists`). PR #87: a list no longer interrupts a paragraph, a bullet change stays in the list and a type change without a blank line is text in the item (sane_lists), and `1)` is not a marker. Items are loose or tight one by one as in Python-Markdown (PR #91). Left, with the reason: fenced code in an item (Python-Markdown's fenced_code does not run there and makes an inline `<code>` in a `<p>`; the port's code block is accepted, decided 2026-12-08); table `style` `;` and `&quot;` (the golden files hold the port's output, kept on purpose, decided 2026-12-08); `1)` and paragraph interruption inside block quotes, and a list right after a table, footnote or raw HTML line. Details in PARITY.md.

Match Python-Markdown's markup: `<table><thead><tr><th>…`, column alignment, `sane_lists` (a list type change starts a
new list; no lazy renumbering surprises), nested lists via 4-space indent rules (Python-Markdown requires **4 spaces**
for nested content — verify behaviour on `samples/` and port the difference, e.g. a 2-space nested bullet is *not*
nested in Python-Markdown), loose vs tight `<li><p>`, hard wraps, escaped chars. This is where golden tests earn their
keep.

### T2.5 Admonitions, definition lists, footnotes, abbr, attr_list, md_in_html
**Status (2026-12-08):** done: definition lists (PR #38), admonitions and abbr (PR #51) done. Admonitions and abbreviation definitions are also found in block quotes and in a list item's indented blocks (golden file `containers`), and on an item's first line, `- !!! note` (PR #75; golden file `list-admonitions`). attr_list done (PR #52; `attr_list.rs`, golden file `attr-list`; class order PR #69, after emphasis PR #80); md_in_html block mode done (PR #52; `md_in_html.rs`, golden file `md-in-html`; comments and fences PR #65, `markdown="0"` PR #67, any tag and split tags PR #80), span mode done (PR #77: `markdown="span"`, and `markdown="1"` on `p`, `li`, `td`, `dd`…, read as inline Markdown; headings PR #86; span content: PR #100 reads it as one run of inline Markdown (blank lines, multi-line code spans, split opening tags, indents), renders fences as code blocks, runs unclosed elements to the end, and reads block-level tags like Python-Markdown; known differences left: Python rewrites the quotes and whitespace of raw element tags (`shortcut:` in `span_html`), an empty fence gives `<code></code>` where Python gives `<code>
</code>`, a block tag right after a span start tag inside a `p`, and a mermaid fence inside a raw `pre` or comment in span content (`shortcut:` in `stash_mermaid`); lists in a block-mode `<ul>`/`<ol>` (PR #83, PR #86); footnote markup is Python-Markdown's (PR #52; golden file `footnotes`), the marker placed as py-md-view does (PR #59, #68, #80; a marker under a paragraph is left as it is, decided 2026-12-08, PR #82). Accepted as it is (2026-12-08): the body of an admonition in a tight list item (section 11). Left in md_in_html, recorded in section 11: `markdown="0"`/`"block"` on a heading, and a plain child's `markdown` attributes inside a block-mode element.

Pre-pass over source lines (like the mermaid preprocessor) or tree post-pass:
- `!!! type "Title"` + 4-space body → `<div class="admonition type"><p class="admonition-title">Title</p>…</div>`;
  default title = type capitalised; `!!! note ""` hides it; extra classes tolerated; `???` unsupported; nested blocks ok.
- `Term\n:   Definition` → `dl/dt/dd`; footnotes `[^1]` → `<sup id="fnref:1"><a class="footnote-ref" href="#fn:1">1</a></sup>` and a
  `<div class="footnote"><hr><ol>…<a class="footnote-backref" …>↩</a>` section, ordered by first reference;
  `*[HTML]: text` → `<abbr title>` on every whole-word occurrence; attr_list `{: .cls #id key=val }` on headings,
  paragraphs, list items, images (`width`/`height`), links; `<div markdown="1">` (low priority, last).
**Tests:** one fixture per extension from the Python-Markdown docs + golden files.

### T2.6 Task lists — match the Python quirk
**Status (2026-12-05):** done: pulldown-cmark's task lists are off, so `_task_lists` makes the checkboxes and the `task-item` class, with the Python quirk.

Only list items whose rendered `<li>` **starts** with `[ ]`/`[x]`/`[X]` + whitespace become
`<input type="checkbox" disabled [checked]>` (regex `<li>(\s*)\[([ xX])\]\s+` from `markdown_render.py`), so tight items
only; loose items keep literal `[ ]`. Keep the quirk (default) and note it in PARITY.md.

### T2.7 Mermaid fences (port `markdown_render.py:17-87`)
**Status (2026-12-05):** done: fences, including the `~~~ { .mermaid }`/```` ```{.mermaid} ```` wrapper forms, become the right markup and render (PR #46, PR #52; golden file `mermaid`). A fence inside a list item stays a diagram (PARITY.md).

Detect `` ```mermaid ``/`~~~mermaid` with ≤3 spaces indent, optional `{ .mermaid }`/`{mermaid}` wrapper; **not** inside
another fence or raw-HTML `pre/script/style/textarea/comment` blocks; closing fence = same char, ≥ opening length, ≤3
spaces indent, nothing else; unclosed runs to EOF; body never escaped/highlighted/smart-quoted (`-->` intact). Output
the same `<figure class="mermaid-figure"><pre class="mermaid">…</pre></figure>` (+ `data-src` copy) Python emits.
Port `tests/test_mermaid_fence.py` cases. (A fence inside a list item is a diagram in pulldown, code in Python — keep
the diagram, note in PARITY.md.)

### T2.8 Raw HTML
**Status (2026-12-08):** done (PR #36, #38; unclosed `<script>` escaped PR #57). A raw block ends at its end tag as in Python-Markdown (PR #90); text after the end tag, `<hr>`, tags CommonMark does not list and blank lines inside a raw block follow Python-Markdown (PR #94); the differences left are listed in section 11.

Passes through (the browser renders it) **after** the sanitiser of T1.4. Nothing else to implement; add regression tests
for the README-style snippets (`<p align="center">`, `<details>`, `<kbd>`, inline `<svg>`, `<img width=…>`).

### T2.9 Images in documents
**Status (2026-12-05):** relative images load through the protocol; rewrite table in `tests/image_src.rs` (PR #52). Differences from py-md-view, left as they are (they follow the T1.4 serving policy, the person's call): `../x` outside the open document's folder is refused, an absolute `file:` URL does not load from the http page, and `/x` is not the drive's root.

Handled by the browser + custom protocol (T1.4): relative paths, percent-decoding, `file:` URLs, `https:`, `data:`.
Rust work: rewrite `src` attributes of relative/`file:` images to the protocol URL (or whatever `documents.py` does) and
refuse network paths (`\\host\x`); SVG/GIF/APNG/WebP animation, EXIF orientation and HiDPI come free.
**Test:** rewrite table: relative, `../x`, spaces/`%20`, `#`/`?` in names, drive path, UNC (refused), `data:`, `https:`.

---

## 3. Document kinds (`documents.py`)

Rust produces the **HTML payload and metadata** Python produces for each kind (`DocumentView`-like struct: `kind`, `title`,
`subtitle`, `html`, `dims`, `notes`), handed to JS through the bridge.

### T3.1 Markdown / plain text
**Status (2026-12-04):** done (PR #40).

Markdown via T2; plain text/unknown = `<pre><code>` verbatim in the doc column (read through `read_text`: BOM/UTF-16/
cp1252/latin-1 fallbacks, 5 MB cap + subtitle "first 5 MB of N MB"). Extension tables in `config.rs` already match.

### T3.2 CSV / TSV
**Status (2026-12-04):** done (PR #39, #40).

Wire the existing `documents.rs` port (delimiter sniffing, quote-aware parse, 5 000-row cap + note "Showing the first
5,000 rows.", info line `{rows:,} rows × {cols} columns · delimiter …`, per-column colour classes `csv-0..9`, alignment
by padding to the column's max char count except the last column). Toggle re-renders
the tab and keeps the scroll (JS restores scroll — see T4.1). Tests exist; extend for the 5 000 cap and padding.

### T3.3 Mermaid files and mermaid.js — `assets.rs`
**Status (2026-12-05):** done (PR #46, PR #52): files and fences render from a hash-checked local copy or the pinned CDN URL with SRI; `--fetch-assets [--force]`, the quiet background fetch at launch, the `mermaid_missing`/`mermaid_arrived` repaint and `--no-mermaid` are ported. The adoption of a pre-pinning `mermaid.min.js` cache is not.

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
**Status (2026-12-08):** done (PR #39, PR #52). `.svgz` is served inflated (`flate2`, capped at `MAX_SERVED_BYTES` of SVG; a truncated or non-gzip file is refused and the page shows "Cannot display this image") and `svg_dimensions` reads its viewBox through gzip (py-md-view reads the raw gzip bytes there and gets none). Raster dimensions and EXIF orientation need no Rust code: py-md-view never decodes images, `viewer_js.py:184-209` takes `naturalWidth`/`naturalHeight` from the engine, which applies EXIF orientation, and `assets/viewer.js` does the same, so the `image` crate stays out. A rotated-JPEG check in the running app is not needed (decided by the person 2026-12-08, PR #82).

`mode-image`: Python (read `documents.py`/`viewer_js.py`) decides what to send (data URI vs file URL; dimensions;
SVG natural size from `svg_dimensions`; subtitle = `human_size`; decode-failure page "Cannot display this image").
Rust: `image` (header-only dimension read, capped), SVG dims via the existing `documents.rs`, `.svgz` gunzip with a size
cap (`flate2`), EXIF orientation dims swap, 0-byte/truncated file → the error payload, never a panic. Serve bytes
through the custom protocol (T1.4) rather than base64 for big files. Fit/zoom/pan/checkerboard are CSS/JS.

### T3.5 Welcome and error pages (`page.py:267-308`)
**Status (2026-12-04):** done (PR #36, #40).

Port the Start page ("Nothing open", hint line with `kbd` chips), "File not found", "That is a folder", "Cannot read
this file" (OS error), "Failed to render" (`TypeName: message`), each with its button. A bad document never takes the
viewer down: catch with `Result`, no `catch_unwind`. **With no path argument open the Start tab** (remove the README
fallback).

---

## 4. Application state and navigation (`app.py`) — `src/viewer.rs`, `tabs.rs`

### T4.1 Tab model — rewrite `tabs.rs`
**Status (2026-12-05):** done: tabs in `host.rs`, per-tab Back/Forward with `tabs::History` (PR #47), scroll kept across reload, tab switch and CSV alignment (PR #48).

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
**Status (2026-12-08):** done (PR #51, #52, #78). Cache (PR #51): documents cached by path, mtime, length and CSV alignment (32), folder listings by mtime (128); reload drops the entry. **Async (PR #52):** every call from the page runs in order on one call thread (as pywebview runs API calls off the UI thread), the watcher applies changes on its own thread, and the UI thread only loads URLs and runs scripts; a load older than the page shown is dropped (`newer_page`). As in Python there is no loading state: the old page stays until the new one is built. Done in PR #78: the window opens first and the first page is built after it, like later pages.

Cache `(canonical path, mtime, csv_align)` → payload, max 32 (evict oldest). Reload (F5/button) invalidates that path and
keeps scroll. Tab switch never re-parses. Reading, parsing and highlighting run on a worker thread; the UI thread only
evaluates the resulting script. A 5 MB markdown file must not freeze the window (JS shows its loading state — check how
Python signals it).

### T4.3 File watching (`app.py:482-515`, `tests/test_watcher.py`)
**Status (2026-12-05):** done (PR #51): one thread polls shown documents every 0.7 s, 150 ms settle; active tab reloads keeping scroll, background tab gets the stale dot; `--no-watch` skips the thread.

Poll every 0.7 s on a thread (`--no-watch` off). Per path (deduped across tabs) remember mtime at paint; on change wait
150 ms, require stable mtime, update, invalidate cache; **active tab → refresh with scroll kept; background tab → mark
stale** (JS draws the dot on the tab and on the open-documents row; cleared and re-read when selected). Deleted/
unreadable: no crash, no loop. Existing `watcher.rs` is the base. Port `test_watcher.py` with a temp dir.

### T4.4 Links (`app.py:432-461`) — `links.rs` + bridge `open_link`
**Status (2026-12-05):** done (PR #41); dialogs run on the call thread without holding the state (PR #52: `dialog_call`). Python's are owned by the window (modal); ours have no parent (`State.ask` is a fn pointer), so the window stays usable and page calls queue behind the dialog.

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
**Status (2026-12-05):** done (PR #36, PR #52): per-directory cache, anchor = `documents_anchor` (commonpath of the documents' folders, first folder across drives), drive letters probed one thread each with a 250 ms start-up wait (`probe_drives`), later ones added to the roots for the next page.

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
**Status (2026-12-05):** done: picker, filters, multi-select, close, fullscreen; the dialog runs on the call thread without the state (PR #52). No parent window yet.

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
**Status (2026-12-07):** done. Parsing works (also `--zoom=F`), as do style, font, zoom, `--debug`, `--register`/`--unregister` (T6.3), `--new-window` (T6.2), `--no-watch` (T4.3) and "no such file" + exit 1 (now checked before the hand-off, so a missing file never opens a window), `~` expansion and `--help` with every option and the shortcuts (PR #52). `--fetch-assets [--force]` and `--no-mermaid` work (T3.3, PR #52). Done: `~user` is a sibling of the home folder named `user`, as Python guesses on Windows, only when the home folder is named after the current user; a name such as `..` or `a:b` is left as given (PR #83).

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
**Status (2026-12-05):** done (PR #51): `File::try_lock` on `instance.lock`, loopback listener with token in `instance.json`, hand-off with retry, window raised without un-maximising, record removed only if ours.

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
**Not possible under the house rules (2026-12-08, PR #81):** the Explorer notify after registration (`SHChangeNotify`) needs `unsafe`, which AGENTS.md forbids, so it is not done. The output says a sign-out or Explorer restart may be needed. It is out of scope unless the house rules change.

**Status (2026-12-08):** done (PR #51): `winreg` behind a trait with an in-memory fake in tests; ProgIDs, extension defaults, `OpenWithProgids`, right-click verbs, unregister resets only our defaults. Not done: Explorer notify (`SHChangeNotify` needs `unsafe`; the output says a sign-out may be needed). The icon and version resource are embedded by `build.rs` (`winresource`, PR #52).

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
**Status (2026-12-04):** done.

Same file as Python (`%LOCALAPPDATA%\md-view\prefs.json`, XDG/macOS equivalents) and **same keys**: `style`,
`style_default` (**always written**, `"github-ext"`), `zoom`, `fit`, `font`, `csv_align` (default false), `sidebar`,
`sidebar_width`, `docs_height`, `panes{docs,files}`, `expanded`, `doc_collapsed`; preserve unknown keys; atomic write
(exists). Python does not persist window geometry — don't either.

---

## 7. Verification, polish, release

### T7.1 Side-by-side visual parity (do it, attach evidence in the PR)
**Status (2026-12-08):** done. Accepted by the person without a side-by-side run (PR #84).

With the page identical, differences should be only the engine. Run Python
`E:\dev\perso\py-md-view\.venv\Scripts\python.exe md-view.py <file> --new-window --style <s>` and Rust
`cargo run -- <file> --new-window --style <s>` at 1100×820 / 100 %. Capture (Win+Shift+S or `PrintWindow`) for
`{light, dark, github, github-ext} × {samples/demo.md, samples/flow.mmd, samples/sketch.svg, samples/table.csv, a PNG with
alpha, a 5000×3000 JPEG, the Start page, an error page}` plus: sidebar with 3 tabs in 2 folders, find with hits, 200 %
zoom in github-ext vs light, Font and Style menus open, stale-tab dot, long table in github-ext, admonition/footnote/
def-list document, 5 000-row aligned CSV. Any layout/colour difference is a bug in the port (HTML, CSS or bridge), not
tolerance. Keep screenshots out of the repo.

### T7.2 Performance and robustness
**Decision (2026-12-08, PR #81):** accepted by the person without a performance measurement.

**Measured (2026-12-08, release build, Windows 11, time from process start to the first window handle):** a clean
launch shows the window after 22–100 ms (small `.md`). After a crash or kill, `%LOCALAPPDATA%\md-view\instance.json`
keeps a dead PID; the next launch waits about 2040 ms on the hand-off to that port before it opens its own window,
for both a small and a 5 MB `.md`. A normal close removes the record. Idle CPU over 10 s: 0.16% (small), 0.00% (5 MB);
working set 30–40 MB. Not measured: the time until page content is visible, and the render time of the 5 MB file.
Stale-record fix: PR #95 (merged).

**Status (2026-12-08):** robustness done (PR #52) (`tests/robustness.rs`: empty, invalid UTF-8, binary, BOMs, 10 MB single line,
10 000-deep quote/list/HTML/emphasis/links, indented nesting up to the 5 MB read cap, 1 000 000 markers, tabs, odd file
names, folder/missing/deleted/dangling paths, malformed IPC); no panic or unbounded growth found. Performance: partial
(window and idle CPU measured above; first content paint and 5 MB render still not measured).

Window visible quickly (<300 ms to first paint for a small `.md`; webview creation is the floor — measure); 5 MB markdown
renders off-thread; no per-frame/per-poll disk I/O beyond the 0.7 s mtime poll; idle CPU ≈ 0. Robustness tests (Rust side):
invalid UTF-8, 0-byte files, binary renamed `.md`, 10 MB single line, 10 000-deep nested list/quote/HTML (bound recursion,
Rust rule 1), 1 000 000 emphasis markers, paths with Unicode/spaces/`#`/`%`, UNC, dangling symlink, directory as file,
file deleted while open, malformed IPC messages.

### T7.3 Docs and bookkeeping
**Status (2026-12-05):** done: `PARITY.md` rewritten feature by feature and `README.md` made true (finding 14); dead code deleted (finding 15); `ATTRIBUTION.md` lists every direct dependency with its SPDX licence from `cargo metadata` (tao is `Apache-2.0` only, not MIT as it said); `graphify-out/` and `scratchpad/` are in `.gitignore`.

Recreate `PARITY.md`; update this crate's `README.md` (install/run/register, shortcuts identical to Python's, requirements:
WebView2 runtime on Windows / WebKitGTK on Linux, limitations: highlighter token differences vs Pygments); `ATTRIBUTION.md`
for every asset/icon/syntax/theme; delete the dead modules listed under Status that no later task wires (keep
`assets.rs` for T3.3, `watcher.rs` for T4.3, `instance.rs` and `association.rs` for T6.x); remove tracked `scratchpad/pr-*.md` drafts; keep
`graphify-out/` out of git (`.gitignore`).

### T7.4 Release (ask the person before publishing — rule 10)
**Status (2026-12-08):** done: the person tested the release and accepted it (PR #81). CI builds a Windows `.exe` artifact (PR #37) without static CRT; the icon and version resource are now embedded by `build.rs`.

`cargo build --release` → single `md-view.exe` (static CRT `-C target-feature=+crt-static`, embedded icon + version
resource, `windows_subsystem` per T6.1), tested on a clean Windows machine **without** extra runtimes; macOS/Linux build
sanity (Linux: `webkit2gtk-4.1`, `libgtk-3` packages documented). CI is a separate PR (rule 12).

---

## 8. Suggested order for what is left (each bullet = one or more small PRs)

Steps 0 to 6 of the earlier order are done (sections 1 to 7 and 10). What is left is the open Markdown differences
in section 11, "Still open", one small PR each.

---

## 9. Ponytail audit — 2026-11-28 (re-checked 2026-12-04)

Findings 1–5 and 7–12 are fixed or went away with the egui code. 6 (`validate_readonly_content`) was deleted and 13
(modules with no caller) is closed: the modules are wired and the rest deleted (section 10, finding 15; PR #51).

---

## 10. Ponytail audit — 2026-12-04

Assumed load: one person on one PC, files of a few MB, sometimes untrusted or on network drives. Findings 1 and 8
come from reading the code only: reproduce them before fixing. Tick a box when the fix is merged. "PR #51" is the
audit-findings pull request; "PR #52" ported the remaining T-tasks.

### Must fix

- [x] **1. Closing the window while a question is open can freeze the app** (`src/host.rs`, close handler and
  `ask_yes_no`). The call that shows the box holds the state lock, the box does not block the main window, and
  `CloseRequested` locks the same state on the same thread. **Done in #42:** a close during a dialog is ignored
  (`IN_MODAL` check). Not done: making the main window the parent of the dialogs (`State.ask`/`pick` are fn
  pointers and cannot hold the window). Also found while merging it: on Linux every document file was refused with
  403 (doubled leading `/`); fixed in #43, which made CI green again.
- [x] **2. Options that do nothing** (`src/main.rs`, `src/cli.rs`). `--register`, `--unregister`, `--fetch-assets`,
  `--no-watch`, `--no-mermaid`, `--new-window` are accepted silently; `--zoom=1.5` is rejected although Python accepts
  it. Fix: until each exists, answer "not implemented yet"; remove `--register` from `README.md`. (T6.1)
  **Done in #45:** options that did nothing answer "not implemented yet" and `--zoom=1.5` parses. Since then
  `--register`/`--unregister`, `--no-watch` and `--new-window` work (PR #51), so `README.md` documents them
  again. Left: `--fetch-assets`/`--force` and `--no-mermaid` (T3.3).
- [x] **3. Diagrams never appear** (`src/page.rs`, `src/viewer.rs`, `src/assets.rs`). The page never loads the mermaid
  script; `.mmd` files show "not implemented yet". Fix: wire `assets.rs` into the page as `page.py` does. (T3.3)
  **Partly done in #46:** the page loads a hash-checked local mermaid.js or the pinned CDN copy, fences and `.mmd`
  files render. Left: `--fetch-assets`, background fetch, `mermaid_missing` repaint, `--no-mermaid` (T3.3).
- [x] **4. Following a link loses the document** (`src/host.rs`, `show`). No history, Back always disabled, `go_back`
  errors; a link to a missing `.md` leaves only an error page. Fix: back and forward lists per tab. (T4.1)
  **Done in #47:** per-tab Back/Forward with `tabs::History`.
- [x] **5. Reload jumps to the top** (`src/host.rs`, `page_for`). Scroll is always 0 after F5, tab switch or CSV
  alignment. Fix: send the scroll position before the rebuild and keep it per tab. (T4.1)
  **Done in #48:** the scroll position is sent before a rebuild and kept per tab.
- [x] **6. Code is not coloured** (`src/page.rs`). syntect writes class names but `pygments_css` is empty, and the
  comment there says colours are inline, which is wrong. Fix: generate CSS from a syntect theme per style. (T2.3)
  **Done in #49:** per-style CSS from syntect themes (they approximate Pygments' colours).
- [x] **7. Common Markdown comes out wrong** (`src/markdown_render.rs`). Heading ids are `heading-N`, so
  `[go](#my-title)` does nothing; admonitions and abbreviations show as text; the task list class is never added.
  Fix: slug ids first, then one feature at a time. (T2.2, T2.5, T2.6)
  **Done in #50** (slug ids, permalinks) **and PR #51** (admonitions, abbreviations, task lists). Left:
  admonitions and abbreviation definitions only in column 0; attr_list; Python-Markdown footnote markup (T2.5).
- [x] **8. Pictures on mapped network drives probably do not load** (`src/host.rs` `canon`, `src/security.rs`
  `served_file`). A mapped drive likely canonicalises to a `\\server\share` path, which is refused (403). Fix: test
  first. If confirmed, this conflicts with T1.4 ("refuse UNC/network paths"): check what py-md-view does and ask
  the person which policy the port follows before allowing any share path.
  **Done in PR #51:** confirmed (a mapped drive canonicalises to a share path; py-md-view loads such pictures
  through `file://` URLs). A network path is now served only under the folder of a document opened from that share;
  a network path under a local root is still refused from the text alone, before anything touches the share.

### Should fix

- [x] **9. The window freezes while files are read** (`src/host.rs`, `page_for`). Each paint converts the file again
  and rereads every expanded folder on the UI thread. Fix: worker thread and cache by path and mtime. (T4.2)
  **Partly done in PR #51:** rendered documents and folder listings are cached by path and mtime, so tab
  switches and sidebar changes no longer re-render. Left: a document not seen yet is still read and rendered on the
  UI thread (T4.2). **Done in PR #52:** page calls and the watcher run off the UI thread.
- [x] **10. Changes on disk are not noticed** (`src/watcher.rs` has no caller). Fix: one thread polling open files
  every 0.7 s that asks for a repaint. (T4.3)
  **Done in PR #51:** one polling thread, 0.7 s, 150 ms settle, active tab reloads keeping scroll, background
  tab marked stale, `--no-watch`.
- [x] **11. Each opened file starts another window** (`src/instance.rs`). Unused sketch: the lock locks nothing,
  nothing listens; two windows also overwrite each other's prefs. Fix: delete it, then write it fully. (T6.2)
  **Done in PR #51:** rewritten: `instance.lock` with `File::try_lock`, loopback listener with token, hand-off
  with retry, `--new-window`.
- [x] **12. The unused registration code would break associations if wired** (`src/association.rs`). `reg.exe` errors
  are ignored, and unregister leaves `.md` pointing at the deleted ProgID. Fix: delete it, then write T6.3 with a fake
  registry in tests. (T6.3)
  **Done in PR #51:** rewritten with `winreg` behind a trait and a fake registry in tests; unregister resets
  only our defaults. Left: Explorer notify (needs `unsafe`), icon resource (T6.3).
- [x] **13. Comparison tests can pass without testing anything** (`tests/golden.rs`). They read
  `E:\dev\perso\py-md-view`, succeed when it is missing (as in CI) and compare no expected output. Fix: small input
  and expected HTML files under `tests/golden/`. (T2)
  **Done in PR #51:** eleven original fixtures and their expected HTML in `tests/golden/`, six from py-md-view's
  output and five from the port's where it knowingly differs (`tests/golden/README`); no path outside the repository.
- [x] **14. Documents claim features that do not work** (`PARITY.md`, `README.md`): diagrams, watching, registration,
  single instance, back/forward. Fix: mark them "not started" or "partial". (T7.3)
  **Done in PR #51:** `PARITY.md` rewritten feature by feature against the code; `README.md` describes watching,
  mermaid.js and the main differences.
- [x] **15. Unused code and library** (`links::classify_href`, `security::validate_readonly_content`, the TOC builder
  in `markdown_render.rs`, the `image` crate). `classify_href` also follows other link rules than `host.rs`. Fix:
  delete all four; add `image` back when T3.4 reads dimensions.
  **Done in PR #51:** all four deleted (the TOC also from `render_markdown`'s return value); nothing in `src/`,
  `tests/` or `assets/` used them. Add `image` back with T3.4.

---

## 11. Known gaps after PR #52 (CodeRabbit review of ab9bf78)

Recorded when #52 merged. Each is a finding from the CodeRabbit CLI review that was not fixed in that pull request.

### Behaviour
- [x] `--no-mermaid` (`src/host.rs`, `render_document`): the callback text is replaced across the whole document, and `applyStyle` still calls `renderMermaid`, so diagrams are not fully disabled. Pass the setting into the page template and guard every Mermaid entry point. Done in PR #60.
- [x] Newer page load discarded (`src/host.rs`, Load guard): a failed newer load does not settle the discarded older page, so its bridge calls fail with "stale page". Settle it through the pending-state path. Done in PR #61: a superseded load is settled as failed; `a_superseded_page_that_never_loaded_gives_the_screen_back` checks the page on screen comes back.
- [x] `~//a.md` (`src/cli.rs`): repeated separators after `~` drop the home directory. Strip leading separators before joining. Done in PR #54.
- [x] Heading inline code id: `## Use `code`{.x}` gets id `use`, not `use-code`. Done in PR #62.
- [x] Heading ids with attribute lists in edge cases (`src/markdown_render.rs`, `heading_names`): a heading's names do not follow attr_list's run rules after an element that starts a run inside emphasis. Fixed in PR #80: a heading, term or cell takes its attribute list before the inline elements inside it, as attr_list.py walks the tree parent first (`# c *d*{.y} e {.z}` gets class `z`, id `c-d-e`). Raw HTML inside a quoted attribute value (`{.x title="<b>"}`) already gives py-md-view's id; only the value differs, escaped here (`&lt;b&gt;`) where Python writes `<b>` raw.
- [x] An attribute list split across a soft line break (`{.x` newline `.y}`) only arises in a setext heading of several lines, which Python-Markdown does not read as a heading at all (`a` newline `b` newline `===` is one paragraph there, a heading here). A setext difference, not an attr_list one (`src/markdown_render.rs`). Fixed in PR #83: `setext_paragraphs` rewrites the underline under a paragraph of several lines, `---` (three or more) to a thematic break after the paragraph and any other underline to text in it, as Python-Markdown reads them, also in block quotes and list items.
- [x] A heading after a list item without a blank line does not end the list before an indented `!!! note` (`src/markdown_render.rs`). Done in PR #63.
- [x] `#Heading` (no space after the hashes) is a heading in Python-Markdown but a paragraph in pulldown-cmark, so it does not end a list and an indented `!!! note` after it becomes an admonition inside the item (`src/markdown_render.rs`, `lists::is_atx_heading`). Fixed in PR #79: `hash_headings` adds the space to lines that start with `#` at column 0, outside code blocks, raw HTML blocks and tables, so `#word` lines become headings, also mid-paragraph, as in Python-Markdown. Closing hashes fixed in PR #83: the `#` run that ends the line is dropped with or without a space before it (`#Heading#`, `# Heading#`), and kept as text when spaces follow it, as hashheader does (`heading_edits`). `#` lines inside a container fixed in PR #85: `hash_headings` also reads the paragraph lines pulldown-cmark finds in block quotes and list items when what comes before them is exactly what Python-Markdown strips (`container_heading`): any line of a block quote, even mid-paragraph (`> a` / `> #b`), a list item's first line (`- #x`, `1. #x`), and its lines indented four spaces or a tab after a blank line; the later lines of an item's first paragraph (`- a` / `    #b`) and a line with spaces left over (`- a`, blank, `  #b`, which ends the list) stay text, as in Python-Markdown. `#` lines in definitions and footnote definitions fixed in PR #89: `container_heading` also strips a definition's marker (`: `, one to three spaces or a tab after the colon) and a footnote definition's (`[^1]:`) on their first line, and four spaces or a tab on their other lines, and reads any of their lines, even mid-paragraph (`: a` / `    #b`), as Python-Markdown parses their whole text as blocks. Still different: `- #a` then `    #b` (Python-Markdown makes both headings); `: a`, blank, `  #b` (Python-Markdown ends the definition list, pulldown-cmark keeps the paragraph in the `dd`; block structure, not heading detection).
- [x] Markdown straight after a raw HTML block closed on its line, with no blank line (`<li>x</li>`, `<div>x</div>`, `<p>x</p>` or `<ul><li>x</li></ul>`, then `- a`, a paragraph or `# h`): Python-Markdown ends the raw block at its end tag and reads the next line as Markdown; here it stays raw (pulldown-cmark's HTML block runs to the blank line). Checked in PR #85 and left: it is not specific to `<li>` but the general end of a raw HTML block, so the fix belongs in `src/markdown_render/md_in_html.rs`, not a narrow change. Fixed in PR #90: after a top-level raw block's end tag, when nothing else is on its line and the next line is not blank, md_in_html writes a blank line so pulldown-cmark ends the block there, and its rewrite runs for every document with a `<` (`markdown_straight_after_a_raw_block_end_tag_is_read_like_python`). Fixed in PR #94, one commit each: text after the end tag on its line starts a new block, read as a line of its own (`<div>x</div> tail`, `<div>x</div><p>y</p>`); `<hr>` is a raw block that ends with the tag; a closed element of a tag Python-Markdown lists but CommonMark does not (`video`, `canvas`, `math`, `hgroup`, `noscript`, `object`, `output`, `progress`, `map`, `group`) stays raw; a closed top-level raw block stays raw across its blank lines (`<details>` with Markdown after a blank line shows it as text, as in Python-Markdown). Left, with the reason: raw tags inside a block quote or indented in a list item (Python-Markdown's raw HTML runs at the top level only, so there it makes inline HTML in a `<p>` and reads the Markdown inside, `> <div>` / `> *x*` / `> </div>` gives `<p><div>` / `<em>x</em>` / `</div></p>`; matching it means turning off pulldown-cmark's HTML blocks in every container, which changes many outputs and nests block tags in `<p>`: the person's call); a raw block with a fence or a `-->` inside, or unclosed, keeps pulldown-cmark's reading (Python-Markdown reads fences first and runs an unclosed block to the end); more than 64 KiB of text after end tags on one line stays in the last block (keeps the rewrite linear); `<hr></hr>` (the `</hr>` is a raw block here, text in a `<p>` in Python-Markdown).
- [x] Footnote marker sharing a paragraph with other text: py-md-view drops that text and we keep it, showing the marker as literal text. Kept on purpose (PR #64), since dropping text loses data (`src/markdown_render/footnotes.rs`, `place_section`). A marker on its own paragraph, in a loose list item or in a blockquote is replaced by the section (`the_footnote_marker_paragraph_is_replaced_by_the_section`).
- [x] Footnote marker in a tight list item (`- ///Footnotes Go Here///`, no blank line): the marker stays literal and the section goes at the end of the document, where py-md-view places it inside the list (`src/markdown_render/footnotes.rs`, `place_section`). Fixed in PR #68: `place_section` replaces a tight `<li>` holding only the marker with the section, as Python-Markdown 3.11 does (the div sits straight in the `<ul>`).
- [x] Footnote marker in a list item that is not only the marker: py-md-view replaces any element whose text contains `///Footnotes Go Here///`, we replace only one that holds just the marker, so `- foo ///Footnotes Go Here///` and a tight item with a nested list after the marker differ (`src/markdown_render/footnotes.rs`, `place_section`). Fixed in PR #80: a tight item whose leading text holds the marker is replaced whole, its other text and nested list included, as py-md-view does. A paragraph sharing the marker with text is still kept (item above).
- [x] Footnote marker directly under a paragraph with no blank line (`A[^a]` then `- ///Footnotes Go Here///`): py-md-view replaces the whole paragraph, dropping its text and reference; we keep both (`src/markdown_render/footnotes.rs`, `place_section`). **Decision (2026-12-08), by the person: leave it as it is (PR #82).** Keeping the text is deliberate, so this is not an open item.
- [x] md_in_html: `address` takes block content only with `markdown="block"` (`1` stays span mode); an unclosed `<!--` is text; comments in top-level raw text are skipped; a fence inside a comment is not a fence, at top level and in a block; `-->` comments are skipped when finding the closing tag (`src/markdown_render/md_in_html.rs`). Done in PR #65.
- [x] md_in_html: a `markdown="0"` subtree is not kept raw, so its blank lines are parsed as Markdown. Fixed in PR #67: the element is found with the block-mode tag and nesting logic, its blank lines become `<!---->` so it stays one raw HTML block (nested block-mode elements included), and a blank line after its end tag lets Markdown resume only when the element starts its own block, so an enclosing plain raw block is not split (`src/markdown_render/md_in_html.rs`).
- [x] md_in_html: `markdown="0"` and `"block"` on span tags other than `address` (for example `p`), any `markdown` value on tags beyond `BLOCK_TAGS` and `SPAN_TAGS` (for example `table`, `ul`), and an opening tag split over several lines are not read (`src/markdown_render/md_in_html.rs`, `BLOCK_TAGS`, `OPEN`). Fixed in PR #80: `BLOCK_TAGS` is Python-Markdown 3.11's `block_tags`, the modes follow `get_state`, and a tag split over lines (before a blank line, at most 64 lines) is read whole.
- [x] md_in_html, still different: span-mode headings are not read; a `markdown` attribute inside a plain raw HTML block is read, where Python-Markdown leaves it raw (`src/markdown_render/md_in_html.rs`). Fixed in PR #83: a Markdown list straight inside a block-mode `<ul>`/`<ol>` adds its items to the element, with no `<p>` from blank lines between them, as Python-Markdown does (`merge_lists`); a later paragraph in such an item is still a `<p>` in it, where Python-Markdown makes it code after the item. All three fixed in PR #86: a span-mode heading (`markdown="1"` or `"span"` on `h1`…`h6`) is read as inline Markdown and gets an id and a permalink; a plain raw HTML block at the top level stays raw up to its end tag, `markdown` attributes inside it included; a block indented 4 spaces after a blank line following an item in a block-mode `<ul>`/`<ol>` is code after the item. Left: `markdown="0"`/`"block"` on a heading is not read, and inside a block-mode element a plain child's `markdown` attributes are still read where Python-Markdown drops them.
- [x] `tag_end` can be quadratic on a line of many unterminated `<a` tags, and the code spans are recounted after each comment on a line, so a line of many comments is quadratic too (`src/markdown_render/md_in_html.rs`, `end_of`, `opens_comment`). Fixed in PR #80: tag ends come from one table per line, code spans are read once and restarted after a comment; output is unchanged (`long_lines_of_tags_or_comments_render_in_linear_time`).
- [x] Heading class order (`{: .first class=replace .last }`): `class=` now replaces the classes before it and later `.x` append, as Python-Markdown does (`attr_list.rs`, `block`). Done in PR #69.

### Still open
- [x] Accepted as it is (2026-12-08): List items, differences from Python-Markdown that remain (`src/markdown_render/lists.rs`, PARITY.md): lazy text after an indented block in an item; a bullet change with a nested item; `1)` and a list interrupting a paragraph inside a block quote; a list right after a table row, a footnote definition or a raw HTML line with no blank line.
- [x] Accepted as it is (2026-12-08): Admonition in a tight list item: Python-Markdown leaves the body's paragraphs without `<p>`, the port wraps them.
- [x] Accepted as it is (2026-12-08): `- #a` then `    #b`: Python-Markdown makes both headings; the second line stays text here.

### Tests and docs
- [x] The hostile-document test accepts an unclosed `<script>` verbatim and does not check that `window.__MDV__` still initialises (`src/security.rs`). Done in PR #76: unclosed-script variants are built into a whole page, and the first script must be the nonced `window.__MDV__` initialiser, after the content.
- [x] The `directive` test helper falls back to `default-src` for `base-uri` and `form-action`. Done in PR #76: the fallback was already gone (`0734d90`); the stale comment is fixed and two `should_panic` tests pin it.
- [x] Two Windows drive-probe test races (`src/sidebar.rs`); the deduplication test does not prove deduplication. Done in PR #76: blocked probes are released through a channel and the receiver is drained until it closes; the dedup test anchors at the drive root.
- [x] README limitations are out of date against PARITY.md. Done in PR #76.

### Open questions
- [x] `.svgz` gzip header allocation (`src/documents.rs`): **Decision (2026-12-08), by the person: not needed (PR #82).** Not checked further.
- [x] `base-uri` for `mdview://localhost` on non-Windows webviews: **Decision (2026-12-08), by the person: accepted as it is (PR #82).** Not run on WebKitGTK.

## 12. Ponytail audit — 2026-12-08

Whole-repo audit at `main` 3a1c141 (report from `/ponytail:ponytail-audit`). Load assumed: one person, a few files open at a time. Not read in full: `src/host.rs`, `src/markdown_render.rs`, the md_in_html code end to end, `sidebar.rs`, `page.rs`, `viewer.rs`, `config.rs`, `cli.rs`, `association.rs`, `watcher.rs`, `cache.rs`, and the JS/CSS assets. No must-fix bug found in what was read.

- [x] **Should fix: a silent connection blocks a second launch** (`src/instance.rs`, `serve_one` call in the accept loop, around line 305). The listener handles one connection at a time. A connection that sends nothing holds it for up to `SERVE_TIMEOUT` (5 s). A launch that hands off in that time gives up after `HAND_OFF_TIMEOUT` (2 s) and opens a second window. Fix: `thread::spawn` per accepted connection. Rare; needs a local process that connects and stays silent. **Done in PR #98** (one thread per connection, capped at 16; shortcut: a flood of silent clients can still delay hand-offs).
- [x] **Should fix: `src/host.rs` (2,874 lines) mixes jobs** (window setup, event loop, bridge calls, tabs and history, dialogs, file opening). Split by job, with no behaviour change. First cut: the bridge method `match` (around lines 813–936) into its own module. Not a bug today; it costs time and risk on every change. **Done in PR #97** (bridge calls moved to `src/host/bridge_calls.rs`; `host.rs` 2,874 → 2,676 lines; no behaviour change).
- [x] **Should fix: `src/markdown_render.rs` (2,746 lines) mixes jobs** in the same way. Split by job in a separate change. **Done in PR #101**: split into `code.rs`, `lines.rs`, `admonition.rs`, `abbr.rs`, `headings.rs`, `toc.rs` and `post_process.rs` under `src/markdown_render/`; the root file is 1,512 lines, mostly the `render_markdown` tests, which could move to their own file in a follow-up. No behaviour change.

Checked and fine: no `unwrap`, `expect` or `panic` in non-test code (the crate denies them); every file read is size-capped (text 5 MB, SVG gzip 16 KB, downloads with a SHA-256 check); the bridge key and the instance token are compared in constant time; all 15 dependencies are used.

Verdict: no must-fix bugs in what was read; fix the instance listener first (one line).
