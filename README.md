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
error. `--no-watch`, `--no-mermaid` and `--new-window` are accepted with a warning and have no effect yet.

## Running Tests & Checks

```bash
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```
