//! JS ⇄ Rust bridge via wry IPC (port of pywebview API and app.py evaluate_js).

use serde::{Deserialize, Serialize};

#[derive(Debug, Serialize, Deserialize)]
pub struct IpcMessage {
    pub id: u64,
    pub method: String,
    pub args: serde_json::Value,
}

/// Initialization script injected into the webview before page load to shim `window.pywebview`.
pub fn pywebview_shim_script() -> &'static str {
    r#"
    window.pywebview = {
        api: new Proxy({}, {
            get: (_, method) => (...args) => {
                return new Promise((resolve, reject) => {
                    const id = Math.floor(Math.random() * Number.MAX_SAFE_INTEGER);
                    window.__ipcResolves = window.__ipcResolves || {};
                    window.__ipcResolves[id] = { resolve, reject };
                    if (window.ipc && window.ipc.postMessage) {
                        window.ipc.postMessage(JSON.stringify({ id, method, args }));
                    } else {
                        reject(new Error("IPC channel not available"));
                    }
                });
            }
        })
    };

    window.__ipcResolve = (id, ok, value) => {
        if (window.__ipcResolves && window.__ipcResolves[id]) {
            const { resolve, reject } = window.__ipcResolves[id];
            delete window.__ipcResolves[id];
            if (ok) {
                resolve(value);
            } else {
                reject(new Error(value));
            }
        }
    };

    window.addEventListener('DOMContentLoaded', () => {
        window.dispatchEvent(new Event('pywebviewready'));
    });
    "#
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_shim_script() {
        let script = pywebview_shim_script();
        assert!(script.contains("window.pywebview"));
        assert!(script.contains("pywebviewready"));
    }
}
