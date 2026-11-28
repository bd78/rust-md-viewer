# Current plan — main branch (All Parity Modules Completed)

## Context

All core backend modules, document parsers, rendering engines, security guards, preference resolvers, navigation history, search, zoom steps, and shortcut matchers from `py-md-view` have been fully ported to Rust and merged into `main` across multiple pull requests (#4 through #23).

## Completed Work

- **Links & Path Resolution** (`src/links.rs`, PR #5)
- **Markdown Rendering & Mermaid** (`src/markdown_render.rs`, `src/mermaid_render.rs`, PR #6, #7)
- **Command-Line Parsing** (`src/cli.rs`, PR #8)
- **Mermaid Assets & CDN Caching** (`src/assets.rs`, PR #9)
- **Markdown Tables & Footnotes Parity** (PR #10, #11)
- **CSV Alignment Preferences** (`src/config.rs`, PR #12)
- **Raster Images & SVG Sizing Parity** (PR #13)
- **Tabs & Navigation History** (`src/tabs.rs`, PR #14)
- **Sidebar Directory Listing** (`src/sidebar.rs`, PR #15)
- **File Modification Watcher** (`src/watcher.rs`, PR #16)
- **Font Preferences** (`src/config.rs`, PR #17)
- **Document Search & Find** (`src/find.rs`, PR #18)
- **Zoom Management** (`src/zoom.rs`, PR #19)
- **Keyboard Shortcuts** (`src/shortcuts.rs`, PR #20)
- **File Associations Stub** (`src/association.rs`, PR #21)
- **Read-only Security Policy** (`src/security.rs`, PR #22)
- **PARITY.md Tracking Polish** (PR #23)

## Status

- **76 unit tests** passing successfully.
- Code formatted (`cargo fmt`) and linted (`cargo clippy`).
- Blocked on UI stack decision per `AGENTS.md`.
