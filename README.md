# rust-md-viewer

A read-only desktop viewer for Markdown, Mermaid, CSV, SVG, and images. This is the Rust port of [py-md-view](https://github.com/bd78/py-md-view).

## Requirements

- **Windows:** WebView2 runtime (preinstalled on Windows 11)
- **Linux:** `webkit2gtk-4.1`, `libgtk-3`

## Usage & Installation

```bash
# Run viewer on a file or folder
cargo run -- <file_or_folder>
```

Open files are watched: a change reloads the tab on screen and puts a dot on a background tab. `--no-watch` turns
this off.

Diagrams use `mermaid.min.js` from a hash-checked copy next to the program or in the user cache
(`%LOCALAPPDATA%\md-view\assets\` on Windows), else from the pinned CDN URL. `md-view --fetch-assets` downloads it
into the user cache for offline use (`--force` downloads it again); the download is checked against the pinned
SHA-256 before it is kept. When a document with a diagram is opened at launch and there is no local copy, it is
downloaded in the background, and a page the CDN failed is repainted when it lands. Offline and without a local copy,
each diagram is replaced by a notice and its source. `--no-mermaid` leaves the diagrams' source as text.

### Tabs and single instance

Opening a document while md-view is already running adds a **tab** to the existing window and brings it forward,
instead of starting a second window. Launches that start together (several files opened at once) end up in one
window: a lock file, `instance.lock`, lets only one of them become the window. The running window is found through a
loopback port recorded in `instance.json` in the per-user data folder (`%LOCALAPPDATA%\md-view` on Windows), guarded
by a per-session token so nothing else on the machine can drive it. Pass `--new-window` to get a separate window.

## File associations (Windows)

```powershell
md-view --register     # HKCU only, no administrator rights needed
md-view --unregister
```

`--register` makes md-view the default handler for `.md`, `.markdown`, `.mdown`, `.mkd`, `.mkdn`, `.mdtext`, `.mmd`
and `.mermaid`, and adds a **"View with md-view"** right-click entry for those plus every supported image type. Image
defaults are left alone. The registry stores the absolute path of the program: re-run `--register` after moving it.
Explorer may show the change only after you sign out and back in.

If Windows still opens another app for `.md` afterwards, that extension already has a saved *UserChoice*, which only
you can change: right-click a file, **Open with**, **Choose another app**, md-view, **Always**.

`--unregister` removes all of it; an extension's default is reset only while it still points at md-view. On Linux and
macOS both options print a message and exit with status 2.

## Status and limitations

[PARITY.md](PARITY.md) lists every py-md-view feature with its state. The main differences today:

- Code colours come from syntect themes that approximate Pygments' styles; token boundaries differ too.
- Some list rules are still CommonMark's: a list may interrupt a paragraph, a change of bullet or list type without
  a blank line starts a new list, `1)` is an ordered marker, and a list is loose or tight as a whole.
- `markdown="1"` in raw HTML applies only to block-level elements; span mode and opening tags split over several lines stay raw.
- An image outside the folders of the open documents (`../x.png`), an absolute `file:` URL and a root-relative
  `/x.png` do not load.
- Raster image sizes and EXIF orientation come from the webview and are not yet checked in the running app.
- A `mermaid.min.js` cached before the hash was pinned is not adopted.
- `~user` is not expanded on the command line.
- The side-by-side comparison of the page features with py-md-view is not done yet.

## Running Tests & Checks

```bash
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```
