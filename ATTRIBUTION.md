# Attribution & Licenses

- **Mermaid.js**: MIT License (Copyright (c) 2015-present Knut Sveidqvist, fetched from jsDelivr CDN)
- **App icon** (`src/icon.rs`, window and `.exe`): original, drawn in code for this project (a page with a folded corner and three text lines); no image file
- **assets/viewer.css, assets/viewer.js**: the page stylesheet (`styles.BASE_CSS`) and viewer script (`viewer_js.VIEWER_JS`) of py-md-view, by the same author, copied unchanged (AGENTS.md: the Python app may be ported freely)

## Direct dependencies

Licences as SPDX expressions, from `cargo metadata`; for an `OR` we take the first allowed choice.

- **syntect**: `MIT` (syntax highlighting). The code colours use three of its bundled themes: base16-ocean light and dark (base16, Chris Kempson, MIT) and InspiredGitHub (Seth Lopez, MIT)
- **pulldown-cmark**: `MIT` (Markdown parser)
- **wry**: `Apache-2.0 OR MIT` (WebView host)
- **tao**: `Apache-2.0` (window and event loop)
- **rfd**: `MIT` (native file dialogs and message boxes)
- **open**: `MIT` (opens links and files with the system's handler)
- **dunce**: `CC0-1.0 OR MIT-0 OR Apache-2.0` (path canonicalisation)
- **ureq**: `MIT OR Apache-2.0` (HTTP client, fetches mermaid.js)
- **sha2**: `MIT OR Apache-2.0` (SHA-256 of mermaid.js)
- **hex**: `MIT OR Apache-2.0` (hex encoding)
- **base64**: `MIT OR Apache-2.0` (base64 encoding)
- **getrandom**: `MIT OR Apache-2.0` (page nonce and bridge key)
- **regex**: `MIT OR Apache-2.0` (regular expressions)
- **serde, serde_json**: `MIT OR Apache-2.0` (serialisation)
- **icu_normalizer**: `Unicode-3.0` (Unicode normalisation for heading ids), including its compiled Unicode data
- **winreg** (Windows only): `MIT` (file associations in the registry)
- **winresource** (Windows build script only): `MIT` (embeds the icon and version resource in the executable)
- **tempfile** (tests only): `MIT OR Apache-2.0`
