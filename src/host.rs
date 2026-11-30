//! wry & tao desktop window host for rust-md-viewer.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use serde_json::{json, Value};
use tao::{
    event::{Event, WindowEvent},
    event_loop::{ControlFlow, EventLoop, EventLoopBuilder, EventLoopProxy},
    window::WindowBuilder,
};
use wry::WebViewBuilder;

use crate::bridge::{pywebview_shim_script, IpcMessage};
use crate::cli::Args;
use crate::config::{
    load_prefs, prefs_path, resolve_csv_aligned, resolve_font, resolve_style, ZOOM_STEPS,
};
use crate::page::build_page;
use crate::sidebar::{filesystem_roots, list_directory_json};
use crate::viewer::render_document;

#[derive(Debug)]
pub enum UiEvent {
    Eval(String),
    Quit,
}

/// What the host remembers between calls from the page.
struct State {
    /// Open documents, in the order they were opened; `active` indexes it.
    docs: Vec<PathBuf>,
    active: usize,
    zoom: f64,
    csv_aligned: bool,
}

impl State {
    /// Adds `path` to the open documents unless it is already there, and returns its index.
    /// Renders nothing, so start-up can register every path and paint once.
    fn register(&mut self, path: &Path) -> usize {
        // Canonical, so a file reached by two spellings is one document.
        let path = dunce::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        match self.docs.iter().position(|d| *d == path) {
            Some(i) => i,
            None => {
                self.docs.push(path);
                self.docs.len() - 1
            }
        }
    }

    /// Opens `path` (or switches to it when already open) and returns the script that shows it.
    fn show(&mut self, path: &Path) -> String {
        self.active = self.register(path);
        self.paint()
    }

    /// Script that renders the active document and the open-documents list.
    fn paint(&self) -> String {
        let Some(path) = self.docs.get(self.active) else {
            return String::new();
        };
        let html = render_document(path, self.csv_aligned);
        let name = |p: &Path| {
            p.file_name().map_or_else(
                || p.display().to_string(),
                |n| n.to_string_lossy().into_owned(),
            )
        };
        let docs: Vec<Value> = self
            .docs
            .iter()
            .map(|d| json!({"name": name(d), "path": d.to_string_lossy()}))
            .collect();
        format!(
            "window.showDocument({}, {});window.setDocs({}, {});",
            json!(html),
            json!(name(path)),
            Value::Array(docs),
            self.active
        )
    }
}

/// The first step in ZOOM_STEPS above `zoom` (`dir` = 1) or the last below it (`dir` = -1),
/// clamped at both ends; an off-step zoom such as 1.24 goes to 1.25, not past it.
fn step_zoom(zoom: f64, dir: i32) -> f64 {
    let (lo, hi) = (
        ZOOM_STEPS.first().copied().unwrap_or(1.0),
        ZOOM_STEPS.last().copied().unwrap_or(1.0),
    );
    if dir > 0 {
        ZOOM_STEPS.iter().copied().find(|&s| s > zoom).unwrap_or(hi)
    } else {
        ZOOM_STEPS
            .iter()
            .rev()
            .copied()
            .find(|&s| s < zoom)
            .unwrap_or(lo)
    }
}

/// The zoom from `--zoom`: finite and positive, clamped to ZOOM_STEPS; anything else is 1.0
/// (`setZoom(inf)` or `NaN` would stop the page's script).
fn initial_zoom(zoom: Option<f64>) -> f64 {
    let (lo, hi) = (
        ZOOM_STEPS.first().copied().unwrap_or(1.0),
        ZOOM_STEPS.last().copied().unwrap_or(1.0),
    );
    match zoom {
        Some(z) if z.is_finite() && z > 0.0 => z.clamp(lo, hi),
        _ => 1.0,
    }
}

/// Registers the command-line files as documents and returns the folder the explorer starts at:
/// the first directory given, else the first document's folder.
fn register_startup_paths(state: &mut State, paths: &[PathBuf]) -> Option<PathBuf> {
    let mut first_dir = None;
    for p in paths {
        if p.is_dir() {
            first_dir.get_or_insert_with(|| dunce::canonicalize(p).unwrap_or_else(|_| p.clone()));
        } else {
            state.register(p);
        }
    }
    // shortcut: anchors on the first document's folder, not the common folder of all of them.
    // A missing relative document keeps its spelling, so its parent can be "": no anchor then.
    first_dir.or_else(|| {
        let parent = state.docs.first()?.parent()?;
        (!parent.as_os_str().is_empty()).then(|| parent.to_path_buf())
    })
}

/// `navigation_allowed`, remembering in `loaded` once the page has loaded. A refused URL
/// does not count, so the real page load that follows it is still allowed.
fn allow_navigation(loaded: &std::cell::Cell<bool>, url: &str) -> bool {
    let allowed = navigation_allowed(url, !loaded.get());
    if allowed {
        loaded.set(true);
    }
    allowed
}

/// Whether the webview may load `url`: only the page itself, as the first navigation.
/// `with_html` loads it as `data:text/html;…` on WebView2 and `about:blank` on WebKitGTK; later
/// navigations to either would be a document's link, so they are refused too.
fn navigation_allowed(url: &str, first: bool) -> bool {
    first && (url == "about:blank" || url.starts_with("data:text/html"))
}

/// Whether a refused link goes to the system browser: web pages only, never file: or script URLs.
fn is_web_url(url: &str) -> bool {
    url.split_once(':').is_some_and(|(scheme, _)| {
        scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https")
    })
}

fn open_externally(url: &str) {
    if is_web_url(url) {
        let _ = open::that_detached(url);
    }
}

/// Runs one call from the page: the value its promise resolves to, and a script to run, if any.
fn handle_call(
    state: &Mutex<State>,
    method: &str,
    args: &Value,
) -> Result<(Value, String), String> {
    let mut s = state.lock().map_err(|_| "state poisoned".to_string())?;
    let arg = |i: usize| args.get(i).ok_or(format!("{method}: missing argument {i}"));
    match method {
        "open_path" => {
            let p = arg(0)?.as_str().ok_or("open_path: path is not text")?;
            let p = Path::new(p);
            if !p.is_file() {
                return Ok((Value::Bool(false), String::new()));
            }
            Ok((Value::Bool(true), s.show(p)))
        }
        "open_file" => Ok(match rfd::FileDialog::new().pick_file() {
            Some(p) => (Value::Bool(true), s.show(&p)),
            None => (Value::Bool(false), String::new()),
        }),
        "activate_doc" => {
            let i = arg(0)?
                .as_u64()
                .ok_or("activate_doc: index is not a number")? as usize;
            if i >= s.docs.len() {
                return Err(format!("activate_doc: no document {i}"));
            }
            s.active = i;
            Ok((Value::Bool(true), s.paint()))
        }
        "refresh" => Ok((Value::Null, s.paint())),
        "list_dir" => {
            let p = arg(0)?.as_str().ok_or("list_dir: path is not text")?;
            // An unreadable folder rejects, so the page can retry.
            let nodes = list_directory_json(Path::new(p), &HashSet::new(), 1, 0)
                .map_err(|e| format!("list_dir: cannot read {p}: {e}"))?;
            Ok((json!(nodes), String::new()))
        }
        "zoom_in" | "zoom_out" => {
            s.zoom = step_zoom(s.zoom, if method == "zoom_in" { 1 } else { -1 });
            Ok((json!(s.zoom), format!("window.setZoom({});", s.zoom)))
        }
        "toggle_sidebar" => Ok((Value::Null, "window.toggleSidebar();".to_string())),
        other => Err(format!("unknown method {other}")),
    }
}

/// Runs a call and settles the page's promise for it (see `pywebview_shim_script`).
fn dispatch(state: &Mutex<State>, proxy: &EventLoopProxy<UiEvent>, msg: &IpcMessage) {
    let script = match handle_call(state, &msg.method, &msg.args) {
        Ok((value, js)) => format!("{js}window.__ipcResolve({}, true, {value});", msg.id),
        Err(e) => format!("window.__ipcResolve({}, false, {});", msg.id, json!(e)),
    };
    let _ = proxy.send_event(UiEvent::Eval(script));
}

pub fn run_host(args: Args) -> Result<(), Box<dyn std::error::Error>> {
    let event_loop: EventLoop<UiEvent> = EventLoopBuilder::with_user_event().build();
    let proxy = event_loop.create_proxy();

    let prefs = load_prefs(&prefs_path());
    let style = resolve_style(args.style.as_deref(), &prefs);
    let font = resolve_font(args.font.as_deref(), &prefs);
    let csv_aligned = resolve_csv_aligned(&prefs);
    let zoom = initial_zoom(args.zoom);

    let mut state = State {
        docs: Vec::new(),
        active: 0,
        zoom,
        csv_aligned,
    };
    let anchor = register_startup_paths(&mut state, &args.paths);
    let roots = filesystem_roots(anchor.as_deref());
    let html_content = build_page(style, font, zoom, csv_aligned, &roots);
    let state = Arc::new(Mutex::new(state));

    let window = WindowBuilder::new()
        .with_title("md-view")
        .with_inner_size(tao::dpi::LogicalSize::new(1100.0, 820.0))
        .with_min_inner_size(tao::dpi::LogicalSize::new(420.0, 320.0))
        .build(&event_loop)?;

    let ipc_proxy = proxy.clone();
    let loaded = std::cell::Cell::new(false);
    let webview = WebViewBuilder::new()
        // The init script, and so the host API, runs in any page this webview loads: keep it on ours.
        .with_navigation_handler(move |url| {
            if allow_navigation(&loaded, &url) {
                return true;
            }
            open_externally(&url);
            false
        })
        .with_new_window_req_handler(|url| {
            open_externally(&url);
            false
        })
        // At document creation, so the page's own script can call the API; the main-frame-only
        // variant runs on WebView2's ContentLoading, after the page's inline script.
        .with_initialization_script_for_main_only(pywebview_shim_script(), false)
        .with_ipc_handler(move |request| {
            if let Ok(msg) = serde_json::from_str::<IpcMessage>(request.body()) {
                dispatch(&state, &ipc_proxy, &msg);
            }
        })
        .with_html(&html_content)
        .build(&window)?;

    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;
        match event {
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            }
            | Event::UserEvent(UiEvent::Quit) => *control_flow = ControlFlow::Exit,
            // wry follows corner drags on its own but not maximize/restore: size it explicitly.
            Event::WindowEvent {
                event: WindowEvent::Resized(size),
                ..
            } => {
                let _ = webview.set_bounds(wry::Rect {
                    position: wry::dpi::PhysicalPosition::new(0, 0).into(),
                    size: wry::dpi::PhysicalSize::new(size.width, size.height).into(),
                });
            }
            Event::UserEvent(UiEvent::Eval(script)) if !script.is_empty() => {
                let _ = webview.evaluate_script(&script);
            }
            _ => {}
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zoom_steps_move_and_clamp() {
        assert_eq!(step_zoom(1.0, 1), 1.10);
        assert_eq!(step_zoom(1.0, -1), 0.90);
        assert_eq!(step_zoom(5.0, 1), 5.0);
        assert_eq!(step_zoom(0.25, -1), 0.25);
        // Off-step values move to the neighbouring step, not one past it.
        assert_eq!(step_zoom(1.24, 1), 1.25);
        assert_eq!(step_zoom(1.26, -1), 1.25);
        assert_eq!(step_zoom(1.3, 1), 1.50);
        assert_eq!(step_zoom(1.3, -1), 1.25);
        assert_eq!(step_zoom(9.0, 1), 5.0);
        assert_eq!(step_zoom(0.1, -1), 0.25);
    }

    #[test]
    fn bad_calls_are_errors() {
        let st = Mutex::new(State {
            docs: Vec::new(),
            active: 0,
            zoom: 1.0,
            csv_aligned: false,
        });
        assert!(handle_call(&st, "nope", &json!([])).is_err());
        assert!(handle_call(&st, "open_path", &json!([])).is_err());
        assert!(handle_call(&st, "activate_doc", &json!([3])).is_err());
    }

    #[test]
    fn opening_twice_keeps_one_document_and_switches_back() {
        let dir = tempfile::tempdir().unwrap();
        let (a, b) = (dir.path().join("a.md"), dir.path().join("b.txt"));
        std::fs::write(&a, "# A").unwrap();
        std::fs::write(&b, "B").unwrap();
        let st = Mutex::new(State {
            docs: Vec::new(),
            active: 0,
            zoom: 1.0,
            csv_aligned: false,
        });
        for p in [&a, &b, &a] {
            handle_call(&st, "open_path", &json!([p])).unwrap();
        }
        let s = st.lock().unwrap();
        assert_eq!(s.docs.len(), 2);
        assert_eq!(s.active, 0);
        drop(s);
        let (missing, js) =
            handle_call(&st, "open_path", &json!([dir.path().join("x.md")])).unwrap();
        assert_eq!((missing, js), (json!(false), String::new()));
        let (listing, _) = handle_call(&st, "list_dir", &json!([dir.path()])).unwrap();
        assert_eq!(listing.as_array().map(Vec::len), Some(2));
    }

    #[test]
    fn only_the_first_load_of_our_page_is_allowed() {
        assert!(navigation_allowed("about:blank", true));
        assert!(navigation_allowed(
            "data:text/html;charset=utf-8;base64,PGI+",
            true
        ));
        assert!(!navigation_allowed("about:blank", false));
        assert!(!navigation_allowed("data:text/html;base64,PGI+", false));
        for url in ["https://x", "file:///C:/x", "javascript:alert(1)"] {
            assert!(!navigation_allowed(url, true), "{url}");
        }
        assert!(is_web_url("https://x") && is_web_url("HTTP://x"));
        for url in [
            "file:///C:/x",
            "javascript:alert(1)",
            "about:blank",
            "ms-settings:",
            "x",
        ] {
            assert!(!is_web_url(url), "{url}");
        }
    }

    #[test]
    fn a_refused_navigation_does_not_use_up_the_page_load() {
        let loaded = std::cell::Cell::new(false);
        assert!(!allow_navigation(&loaded, "https://x"));
        assert!(allow_navigation(&loaded, "data:text/html;base64,PGI+"));
        assert!(!allow_navigation(&loaded, "data:text/html;base64,PGI+"));
    }

    #[test]
    fn zoom_from_the_command_line_is_finite_positive_and_clamped() {
        assert_eq!(initial_zoom(None), 1.0);
        for bad in [f64::INFINITY, f64::NEG_INFINITY, f64::NAN, 0.0, -2.0] {
            assert_eq!(initial_zoom(Some(bad)), 1.0, "{bad}");
        }
        assert_eq!(initial_zoom(Some(1.3)), 1.3);
        assert_eq!(initial_zoom(Some(0.01)), 0.25);
        assert_eq!(initial_zoom(Some(99.0)), 5.0);
    }

    #[test]
    fn a_directory_argument_anchors_the_explorer_instead_of_opening() {
        let dir = tempfile::tempdir().unwrap();
        let (file, sub) = (dir.path().join("a.md"), dir.path().join("sub"));
        std::fs::write(&file, "# A").unwrap();
        std::fs::create_dir(&sub).unwrap();
        let canon = |p: &Path| dunce::canonicalize(p).unwrap();

        let mut s = empty_state().into_inner().unwrap();
        let anchor = register_startup_paths(&mut s, &[file.clone(), sub.clone()]);
        assert_eq!(s.docs, [canon(&file)]);
        assert_eq!(anchor, Some(canon(&sub)));

        let mut s = empty_state().into_inner().unwrap();
        let anchor = register_startup_paths(&mut s, std::slice::from_ref(&file));
        assert_eq!(anchor, Some(canon(dir.path())));

        // A missing relative document has an empty parent: no anchor, not "".
        let mut s = empty_state().into_inner().unwrap();
        let anchor = register_startup_paths(&mut s, &[PathBuf::from("no-such-doc-xyz.md")]);
        assert_eq!(anchor, None);
    }

    fn empty_state() -> Mutex<State> {
        Mutex::new(State {
            docs: Vec::new(),
            active: 0,
            zoom: 1.0,
            csv_aligned: false,
        })
    }

    #[test]
    fn refresh_with_no_documents_does_nothing() {
        let st = empty_state();
        assert_eq!(
            handle_call(&st, "refresh", &json!([])).unwrap(),
            (Value::Null, String::new())
        );
    }

    #[test]
    fn list_dir_rejects_an_unreadable_folder() {
        let dir = tempfile::tempdir().unwrap();
        let st = empty_state();
        assert!(handle_call(&st, "list_dir", &json!([dir.path().join("missing")])).is_err());
        let (listing, _) = handle_call(&st, "list_dir", &json!([dir.path()])).unwrap();
        assert_eq!(listing, json!([]));
    }

    #[test]
    fn register_adds_once_without_switching() {
        let dir = tempfile::tempdir().unwrap();
        let (a, b) = (dir.path().join("a.md"), dir.path().join("b.md"));
        let mut s = State {
            docs: Vec::new(),
            active: 0,
            zoom: 1.0,
            csv_aligned: false,
        };
        let got: Vec<usize> = [&a, &b, &a].iter().map(|p| s.register(p)).collect();
        assert_eq!(got, [0, 1, 0]);
        assert_eq!((s.docs.len(), s.active), (2, 0));
    }
}
