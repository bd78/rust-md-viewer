//! The calls the page makes through the bridge (app.py's `Api`), except the ones that show a
//! dialog (`dialog_call` in `host.rs`).

use std::path::Path;

use serde_json::{json, Value};

use super::{canon, clamp_zoom, State, UiEvent, MAX_FIND_QUERY_CHARS};
use crate::config::{is_viewable_ext, FONTS, STYLES};
use crate::documents::suffix;
use crate::sidebar::KEY_SEP;

/// The value at `i`, or `None` when it is missing or null.
fn opt(args: &[Value], i: usize) -> Option<&Value> {
    args.get(i).filter(|v| !v.is_null())
}

pub(super) fn text<'a>(method: &str, args: &'a [Value], i: usize) -> Result<&'a str, String> {
    args.get(i)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("{method}: argument {i} must be text"))
}

fn int(method: &str, args: &[Value], i: usize, default: Option<i64>) -> Result<i64, String> {
    match (opt(args, i), default) {
        (None, Some(d)) => Ok(d),
        (value, _) => value
            .and_then(Value::as_i64)
            .ok_or_else(|| format!("{method}: argument {i} must be a whole number")),
    }
}

fn texts(method: &str, args: &[Value], i: usize) -> Result<Vec<String>, String> {
    match opt(args, i) {
        None => Ok(Vec::new()),
        Some(Value::Array(items)) => Ok(items
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect()),
        Some(_) => Err(format!("{method}: argument {i} must be a list")),
    }
}

/// Runs one call from the page (app.py's `Api`): the value its promise resolves to, and what
/// the window must do next, if anything. Unknown methods and wrong argument types are errors.
pub(super) fn handle_call(
    s: &mut State,
    method: &str,
    args: &[Value],
) -> Result<(Value, Option<UiEvent>), String> {
    let none = |value: Value| Ok((value, None));
    match method {
        "go_back" | "go_forward" => Ok((Value::Null, s.go(method == "go_back"))),
        "mermaid_missing" => Ok((Value::Null, s.mermaid_missing())),
        "refresh" => {
            // Rebuilt from disk, as app.py's `refresh`: the cache key can miss an edit that
            // kept the time and the length.
            if let Some(path) = s.current().cloned() {
                s.docs_cache.retain(|(p, _, _)| *p != path);
            }
            Ok((Value::Null, Some(s.paint())))
        }
        "save_scroll" => {
            let fraction = opt(args, 0)
                .and_then(Value::as_f64)
                .ok_or_else(|| format!("{method}: argument 0 must be a number"))?;
            if let Some(h) = s.history.get_mut(s.active) {
                h.scroll = clamp_scroll(fraction);
            }
            none(json!(true))
        }
        "open_external" => {
            let url = text(method, args, 0)?;
            let scheme = url.split_once(':').map(|(s, _)| s.to_ascii_lowercase());
            if matches!(scheme.as_deref(), Some("http" | "https" | "ftp" | "mailto")) {
                let _ = open::that_detached(url);
            }
            none(Value::Null)
        }
        "select_tab" => Ok((Value::Null, s.select_tab(int(method, args, 0, None)?))),
        "close_tab" => Ok((Value::Null, s.close_tab(int(method, args, 0, Some(-1))?))),
        "next_tab" | "prev_tab" => Ok((Value::Null, s.step_tab(method == "next_tab"))),
        "list_dir" => none(State::list_dir(text(method, args, 0)?)),
        "set_expanded" => {
            s.expanded = texts(method, args, 0)?
                .into_iter()
                .filter(|k| k.contains(KEY_SEP))
                .collect();
            s.persist();
            none(json!(true))
        }
        "set_doc_collapsed" => {
            s.doc_collapsed = texts(method, args, 0)?
                .iter()
                .filter(|p| !p.is_empty())
                .map(|p| canon(Path::new(p)))
                .collect();
            s.persist();
            none(json!(true))
        }
        "open_from_tree" => {
            let path = Path::new(text(method, args, 0)?);
            // Folders are expanded by the tree, not opened; the tree lists only viewable files.
            if path.is_dir() || !path.exists() || !is_viewable_ext(&suffix(path)) {
                return none(json!(false));
            }
            Ok((json!(true), Some(s.open_tab(path))))
        }
        "set_sidebar" => {
            let visible = match opt(args, 0) {
                None => true,
                Some(v) => v
                    .as_bool()
                    .ok_or_else(|| format!("{method}: argument 0 must be true or false"))?,
            };
            let width = int(method, args, 1, Some(0))?;
            let panes = match opt(args, 2) {
                None => None,
                Some(Value::Object(map)) => Some(map),
                Some(_) => return Err(format!("{method}: argument 2 must be an object")),
            };
            let docs_height = int(method, args, 3, Some(0))?;
            // Every argument is checked above: a rejected call changes nothing.
            s.sidebar_visible = visible;
            if width != 0 {
                s.sidebar_width = width.clamp(160, 640);
            }
            if docs_height != 0 {
                s.docs_height = docs_height.clamp(60, 1200);
            }
            if let Some(map) = panes {
                // Only the two panes there are: the page cannot grow prefs.json.
                s.panes = ["docs", "files"]
                    .iter()
                    .filter_map(|k| {
                        map.get(*k)
                            .and_then(Value::as_bool)
                            .map(|b| (k.to_string(), json!(b)))
                    })
                    .collect();
            }
            s.persist();
            none(json!(true))
        }
        "reveal_active" => {
            if !s.reveal_current() {
                return none(json!(false));
            }
            Ok((json!(true), Some(s.paint())))
        }
        "toggle_fullscreen" => Ok((Value::Null, Some(UiEvent::ToggleFullscreen))),
        "set_find_query" => {
            let query = match opt(args, 0) {
                None => "",
                Some(v) => v
                    .as_str()
                    .ok_or_else(|| format!("{method}: argument 0 must be text"))?,
            };
            s.find_query = query.chars().take(MAX_FIND_QUERY_CHARS).collect();
            none(json!(true))
        }
        "set_font" => {
            let name = text(method, args, 0)?;
            if !FONTS.contains(&name) {
                return none(json!(false));
            }
            s.font = name.to_string();
            s.persist();
            none(json!(true))
        }
        "toggle_csv_align" => {
            s.csv_align = !s.csv_align;
            s.persist();
            Ok((json!(s.csv_align), Some(s.paint())))
        }
        "save_view_prefs" => {
            let Some(Value::Object(state)) = opt(args, 0) else {
                return Err(format!("{method}: argument 0 must be an object"));
            };
            // Both checked before anything changes: a rejected call changes nothing.
            let zoom = state.get("zoom").map(Value::as_f64);
            let fit = state.get("fit").map(Value::as_bool);
            if matches!(zoom, Some(None)) || matches!(fit, Some(None)) {
                return none(json!(false));
            }
            if let Some(Some(z)) = zoom {
                s.zoom = clamp_zoom(z);
            }
            if let Some(style) = state.get("style").and_then(Value::as_str) {
                if STYLES.contains(&style) {
                    s.style = style.to_string();
                }
            }
            if let Some(Some(f)) = fit {
                s.fit = f;
            }
            s.persist();
            none(json!(true))
        }
        other => Err(format!("unknown method {other}")),
    }
}

/// A scroll position from the page: a fraction of the scrollable height (viewer.js's
/// `__mdv_scroll`), so anything outside 0..=1 is clamped and a non-finite one is the top.
pub(super) fn clamp_scroll(fraction: f64) -> f64 {
    if fraction.is_finite() {
        fraction.clamp(0.0, 1.0)
    } else {
        0.0
    }
}
