//! JS ⇄ Rust bridge (port of py-md-view's exposed `dispatch` and app.py's `Api`).
//!
//! The viewer script (`assets/viewer.js`, unchanged) calls
//! `window.pywebview.api.dispatch(key, method, args)` and expects a promise. The shim below
//! provides exactly that over wry's IPC channel; Rust settles the promise by evaluating
//! `window.__ipcResolve(key, id, ok, value)`. The key is the page's bridge key: each page is loaded
//! as `…/page/<n>#<key>`, the script moves the key out of the URL into its closure, and a call
//! with any other key (a stale page, or no key) is refused. Every repaint rotates it.
//!
//! Every call the viewer script makes (method — arguments → what the promise resolves to):
//! - `close_tab` — index (number, -1 = active; optional) → null
//! - `go_back`, `go_forward` — none → null
//! - `list_dir` — folder path (string) → `{path, entries: [{name, path, dir}], more, denied}`
//! - `mermaid_missing` — none → null; repaints once when a verified mermaid.js exists, now or
//!   when the launch download lands
//! - `new_tab` — none → first chosen path (string) or null
//! - `next_tab`, `prev_tab` — none → null
//! - `open_external` — URL (string; http, https, ftp or mailto only) → null
//! - `open_from_tree` — file path (string) → bool
//! - `open_path` — link href (string; `a.href`, so usually one of our `/file/` URLs) → bool
//! - `pick_file` — none → first chosen path (string) or null
//! - `refresh` — none → null
//! - `reveal_active` — none → bool
//! - `save_scroll` — scroll fraction (number, clamped to 0..=1), sent by the shim ahead of every
//!   other call → true
//! - `save_view_prefs` — `{zoom, style, fit, mode}` → bool
//! - `select_tab` — index (number) → null
//! - `set_doc_collapsed` — folder paths (array of strings) → true
//! - `set_expanded` — node keys (array of strings) → true
//! - `set_find_query` — text (string) → true
//! - `set_font` — font name (string) → bool
//! - `set_sidebar` — visible (bool), width (number), panes (`{docs, files}`), docs height
//!   (number); all optional → true
//! - `toggle_csv_align` — none → the new setting (bool)
//! - `toggle_fullscreen` — none → null
//!
//! Rust → JS is only `window.__ipcResolve`. app.py instead asks the page for
//! `window.__mdv_scroll()` before a repaint; here the shim sends it with `save_scroll`.

use serde::Deserialize;
use serde_json::Value;

/// Largest message accepted from the page; nothing the viewer sends comes near it.
pub const MAX_MESSAGE_BYTES: usize = 1 << 20;

#[derive(Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct IpcMessage {
    pub id: u64,
    pub key: String,
    pub method: String,
    pub args: Vec<Value>,
}

/// The message in `body`, or `None` when it is too large or not the shim's shape.
pub fn parse_message(body: &str) -> Option<IpcMessage> {
    if body.len() > MAX_MESSAGE_BYTES {
        return None;
    }
    serde_json::from_str(body).ok()
}

/// Whether `given` is the current page's key: never an empty key, compared in constant time.
pub fn key_matches(given: &str, current: &str) -> bool {
    if current.is_empty() || given.len() != current.len() {
        return false;
    }
    given
        .bytes()
        .zip(current.bytes())
        .fold(0u8, |acc, (a, b)| acc | (a ^ b))
        == 0
}

/// The script that settles call `id`, made with `key`, in the page. Values go through
/// serde_json, never string concatenation, so a reply cannot become code. The key ties the
/// reply to the page that asked: ids restart at 1 in every page, and a reply queued before a
/// repaint can run in the next page.
pub fn reply_script(key: &str, id: u64, result: &Result<Value, String>) -> String {
    let key = Value::String(key.to_string());
    match result {
        Ok(value) => format!("window.__ipcResolve({key}, {id}, true, {value});"),
        Err(error) => format!(
            "window.__ipcResolve({key}, {id}, false, {});",
            Value::String(error.clone())
        ),
    }
}

/// Initialization script, run before the page's own scripts: `window.pywebview.api.dispatch`
/// over wry's IPC channel. Non-writable, so nothing in the page can swap it.
pub fn pywebview_shim_script() -> &'static str {
    r##"(function () {
  "use strict";
  var pending = new Map(), next = 0;
  function settle(key, id, ok, value) {
    var p = pending.get(id);
    if (!p || p.key !== key) return; // a call made by the page this one replaced
    pending.delete(id);
    if (ok) p.resolve(value); else p.reject(new Error(String(value)));
  }
  function dispatch(key, method, args) {
    return new Promise(function (resolve, reject) {
      if (!window.ipc || typeof window.ipc.postMessage !== "function") {
        reject(new Error("IPC channel not available"));
        return;
      }
      var id = ++next, message;
      try {
        key = String(key);
        message = JSON.stringify({
          id: id, key: key, method: String(method),
          args: Array.isArray(args) ? args : []
        });
      } catch (e) { reject(e); return; }
      // The host drops a larger message unanswered (MAX_MESSAGE_BYTES): refuse it here.
      if (new TextEncoder().encode(message).length > 1048576) {
        reject(new Error("message too large"));
        return;
      }
      // app.py reads the scroll position before a repaint; here the page reports it ahead of
      // each call, so the host keeps it for the active tab. Its reply settles nothing.
      if (String(method) !== "save_scroll" && typeof window.__mdv_scroll === "function") {
        try {
          window.ipc.postMessage(JSON.stringify({
            id: ++next, key: key, method: "save_scroll", args: [Number(window.__mdv_scroll())]
          }));
        } catch (e) { /* a lost position is cosmetic: the call still goes */ }
      }
      pending.set(id, { key: key, resolve: resolve, reject: reject });
      try { window.ipc.postMessage(message); }
      catch (e) { pending.delete(id); reject(e); } // never sent, so never answered
    });
  }
  Object.defineProperty(window, "__ipcResolve", { value: settle });
  Object.defineProperty(window, "pywebview", {
    value: Object.freeze({ api: Object.freeze({ dispatch: dispatch }) })
  });
  // Every navigation rebuilds the page (as py-md-view does), which would reset the explorer to
  // its top. Keep its scroll position across pages; after Reveal, scroll to the revealed file.
  // Here rather than in viewer.js, which stays identical to py-md-view's.
  document.addEventListener("DOMContentLoaded", function () {
    var tree = document.getElementById("filesTree");
    if (!tree) return;
    var SCROLL = "mdv.filesScroll", REVEAL = "mdv.reveal";
    function get(k) { try { return window.sessionStorage.getItem(k); } catch (e) { return null; } }
    function put(k, v) {
      try {
        if (v === null) window.sessionStorage.removeItem(k);
        else window.sessionStorage.setItem(k, v);
      } catch (e) { /* no storage: the explorer starts at the top, as before */ }
    }
    if (get(REVEAL)) {
      put(REVEAL, null);
      var active = document.querySelector("#docsTree .row.active");
      var node = active && active.closest(".node");
      var path = node && node.dataset.path;
      var found = false;
      if (path) {
        var nodes = tree.querySelectorAll(".node");
        for (var i = 0; i < nodes.length; i++) {
          if (nodes[i].dataset.path === path) {
            var row = nodes[i].querySelector(".row");
            if (row) row.scrollIntoView({ block: "center" });
            found = true;
            break;
          }
        }
      }
      if (!found) {
        var top = Number(get(SCROLL));
        if (top > 0) tree.scrollTop = top;
      }
    } else {
      var top = Number(get(SCROLL));
      if (top > 0) tree.scrollTop = top;
    }
    tree.addEventListener("scroll", function () {
      put(SCROLL, String(tree.scrollTop));
    }, { passive: true });
    var reveal = document.getElementById("revealBtn");
    if (reveal) reveal.addEventListener("click", function () { put(REVEAL, "1"); }, true);
  });
})();"##
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn shim_provides_the_dispatch_the_viewer_calls() {
        let script = pywebview_shim_script();
        assert!(script.contains("api: Object.freeze({ dispatch: dispatch })"));
        assert!(script.contains(r#"defineProperty(window, "__ipcResolve""#));
        assert!(crate::page::VIEWER_JS.contains("api.dispatch(bridgeKey, name, args)"));
    }

    #[test]
    fn shim_keeps_the_explorer_position_across_pages() {
        let script = pywebview_shim_script();
        // The page's ids are checked in page.rs; the viewer still tags tree nodes with their path.
        assert!(script.contains(r#"getElementById("filesTree")"#));
        assert!(script.contains("tree.scrollTop = top"));
        assert!(script.contains(r#"put(REVEAL, "1")"#));
        assert!(crate::page::VIEWER_JS.contains("node.dataset.path = item.path"));
    }

    #[test]
    fn shim_registers_a_call_only_once_it_can_be_sent_and_forgets_it_if_sending_fails() {
        let script = pywebview_shim_script();
        let at = |needle: &str| script.find(needle).unwrap();
        assert!(at("JSON.stringify") < at("pending.set(id"));
        assert!(at("pending.set(id") < at("window.ipc.postMessage(message)"));
        assert!(script.contains("catch (e) { pending.delete(id); reject(e); }"));
    }

    #[test]
    fn shim_refuses_a_message_the_host_would_drop_before_registering_it() {
        let script = pywebview_shim_script();
        let at = |needle: &str| script.find(needle).unwrap();
        let limit = format!("encode(message).length > {MAX_MESSAGE_BYTES})");
        assert!(at(&limit) < at("pending.set(id"));
        assert!(at("JSON.stringify") < at(&limit));
    }

    #[test]
    fn shim_reports_the_scroll_position_ahead_of_each_call() {
        let script = pywebview_shim_script();
        let at = |needle: &str| script.find(needle).unwrap();
        assert!(script.contains(r#"method: "save_scroll", args: [Number(window.__mdv_scroll())]"#));
        assert!(script.contains(r#"String(method) !== "save_scroll""#));
        // Sent before the call itself, so the host has it before the repaint.
        assert!(at(r#"method: "save_scroll""#) < at("window.ipc.postMessage(message)"));
        assert!(crate::page::VIEWER_JS.contains("window.__mdv_scroll = function"));
    }

    #[test]
    fn shim_settles_only_calls_made_with_the_replys_key() {
        let script = pywebview_shim_script();
        assert!(script.contains("function settle(key, id, ok, value)"));
        assert!(script.contains("if (!p || p.key !== key) return;"));
        assert!(script.contains("pending.set(id, { key: key,"));
    }

    #[test]
    fn messages_are_checked_for_shape_and_size() {
        let ok = r#"{"id":1,"key":"k","method":"refresh","args":[]}"#;
        assert_eq!(
            parse_message(ok),
            Some(IpcMessage {
                id: 1,
                key: "k".into(),
                method: "refresh".into(),
                args: vec![]
            })
        );
        for bad in [
            "",
            "garbage",
            r#"{"id":1,"key":"k","method":"refresh","args":{}}"#,
            r#"{"id":-1,"key":"k","method":"refresh","args":[]}"#,
            r#"{"id":1,"key":2,"method":"refresh","args":[]}"#,
            r#"{"id":1,"method":"refresh","args":[]}"#,
            r#"{"id":1,"key":"k","method":"refresh","args":[],"x":1}"#,
        ] {
            assert_eq!(parse_message(bad), None, "{bad}");
        }
        let huge = format!(
            r#"{{"id":1,"key":"k","method":"set_find_query","args":["{}"]}}"#,
            "x".repeat(MAX_MESSAGE_BYTES)
        );
        assert_eq!(parse_message(&huge), None);
    }

    #[test]
    fn only_the_current_key_passes() {
        assert!(key_matches("abc", "abc"));
        for bad in ["", "abd", "ab", "abcd", "é"] {
            assert!(!key_matches(bad, "abc"), "{bad}");
        }
        assert!(!key_matches("", ""), "no page, no bridge");
    }

    #[test]
    fn replies_are_json_not_code() {
        assert_eq!(
            reply_script("k", 7, &Ok(json!({"a": "</script>"}))),
            r#"window.__ipcResolve("k", 7, true, {"a":"</script>"});"#
        );
        assert_eq!(
            reply_script("k\");x(\"", 8, &Err("x\"); alert(1); (\"".into())),
            r#"window.__ipcResolve("k\");x(\"", 8, false, "x\"); alert(1); (\"");"#
        );
    }
}
