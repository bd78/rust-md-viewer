//! Window and web view settings that mirror what pywebview applies for py-md-view (T1.1, T5).

use std::fmt::Display;
use std::path::{Path, PathBuf};
use wry::{WebContext, WebViewBuilder};

/// Microsoft's WebView2 page, with the runtime download.
pub const WEBVIEW2_URL: &str = "https://developer.microsoft.com/microsoft-edge/webview2/";

/// pywebview turns WebView2's default context menu off unless debugging; wry always enables it,
/// so the page cancels it instead.
const NO_CONTEXT_MENU: &str =
    "document.addEventListener('contextmenu', function (e) { e.preventDefault(); }, true);";

/// The window icon: the app icon at 32 pixels.
pub fn window_icon() -> Option<tao::window::Icon> {
    let size = 32;
    tao::window::Icon::from_rgba(crate::icon::rgba(size), size, size).ok()
}

/// A web view profile folder under the per-user data dir: WebView2's default sits next to the
/// executable, which may not be writable.
pub fn web_context(data_dir: &Path) -> WebContext {
    WebContext::new(Some(web_data_dir(data_dir)))
}

fn web_data_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("WebView2")
}

/// Applies pywebview's settings (`edgechromium.py`): private mode, so nothing the page stores
/// outlives the process, and browser keys (Ctrl+P, Ctrl+R, F12...) and the context menu only
/// with `--debug`.
pub fn configure(builder: WebViewBuilder<'_>, debug: bool) -> WebViewBuilder<'_> {
    let builder = builder.with_incognito(true);
    #[cfg(windows)]
    let builder = {
        use wry::WebViewBuilderExtWindows;
        builder.with_browser_accelerator_keys(debug)
    };
    if debug {
        builder
    } else {
        builder.with_initialization_script(NO_CONTEXT_MENU)
    }
}

/// The message shown when the web view cannot be created; on Windows that is almost always a
/// missing WebView2 runtime.
pub fn webview_failed(error: &dyn Display) -> String {
    if cfg!(windows) {
        format!(
            "The web view could not be created ({error}).\n\nmd-view needs the Microsoft Edge \
             WebView2 Runtime. Download it from:\n{WEBVIEW2_URL}"
        )
    } else {
        format!(
            "The web view could not be created ({error}).\n\nmd-view needs WebKitGTK \
             (webkit2gtk-4.1)."
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_icon_is_valid() {
        assert!(window_icon().is_some());
    }

    #[test]
    fn web_data_lives_in_the_data_dir() {
        let dir = Path::new("data");
        assert_eq!(web_data_dir(dir), dir.join("WebView2"));
    }

    #[test]
    fn failure_message_names_the_cause() {
        let text = webview_failed(&"0x80070002");
        assert!(text.contains("0x80070002"));
        if cfg!(windows) {
            assert!(text.contains(WEBVIEW2_URL));
        }
    }
}
