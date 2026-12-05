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

`--register`, `--unregister` and `--fetch-assets` are not implemented yet: they print a message and exit with an
error. `--no-watch` and `--no-mermaid` are accepted with a warning and have no effect yet.

### Tabs and single instance

Opening a document while md-view is already running adds a **tab** to the existing window and brings it forward,
instead of starting a second window. Launches that start together (several files opened at once) end up in one
window: a lock file, `instance.lock`, lets only one of them become the window. The running window is found through a
loopback port recorded in `instance.json` in the per-user data folder (`%LOCALAPPDATA%\md-view` on Windows), guarded
by a per-session token so nothing else on the machine can drive it. Pass `--new-window` to get a separate window.

## Running Tests & Checks

```bash
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```
