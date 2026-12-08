//! wry & tao window host (port of app.py's `Viewer` and `Api`).
//!
//! As py-md-view does, every navigation rebuilds the whole page (`State::paint`); the page is
//! served by the `mdview` custom protocol (`security.rs`) together with the files under the
//! open documents' folders, so relative images load and the page has no size limit.

use std::borrow::Cow;
use std::cell::Cell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, sync_channel, RecvTimeoutError, Sender, SyncSender, TrySendError};
use std::sync::{Arc, Mutex, MutexGuard};

use serde_json::{json, Map, Value};
use tao::{
    event::{Event, WindowEvent},
    event_loop::{ControlFlow, EventLoop, EventLoopBuilder, EventLoopProxy},
    window::{Fullscreen, WindowBuilder},
};
use wry::http::{header, Request, Response};
use wry::{RequestAsyncResponder, WebViewBuilder};

use crate::assets::{fetch_mermaid, BACKGROUND_FETCH_TIMEOUT};
use crate::bridge::{key_matches, parse_message, pywebview_shim_script, reply_script, IpcMessage};
use crate::cache::Lru;
use crate::cli::Args;
use crate::config::{
    data_dir, is_viewable_ext, load_prefs, prefs_path, resolve_csv_aligned, resolve_font,
    resolve_style, save_prefs, style_bg, Prefs, APP_NAME, DEFAULT_STYLE, FONTS, STYLES, ZOOM_STEPS,
};
use crate::documents::{classify, read_text, suffix, Kind};
use crate::instance::{InstanceServer, Owner};
use crate::links::is_network_path;
use crate::page::{render_document, render_error, render_welcome, token, Sidebar, TabInfo, View};
use crate::security::{
    content_type, is_our_page, local_path_from_href, page_number, page_url, path_from_request,
    read_served, served_file_in, Refusal, MAX_SERVED_BYTES, MERMAID_PATH, SCHEME,
};
use crate::sidebar::{
    build_doc_tree, build_fs_tree, dir_entries, documents_anchor, filesystem_roots, is_under,
    node_key, probe_drives, same_path, FsNode, KEY_SEP,
};
use crate::tabs::History;
use crate::viewer::{document_parts, DocParts};
use crate::watcher::{poll, FileState, POLL, SETTLE};

#[derive(Debug, PartialEq)]
pub enum UiEvent {
    /// Settle a call's promise in the page.
    Eval(String),
    /// Show a freshly built page, number `page_no`. Its result goes back to the state
    /// (`State::load_succeeded`, `State::load_failed`).
    Load {
        url: String,
        title: String,
        background: (u8, u8, u8, u8),
        page_no: u64,
    },
    ToggleFullscreen,
    /// Bring the window forward for files handed off by another launch.
    Raise,
    Quit,
}

/// Bounds the sets saved to prefs: an unbounded set would grow forever (app.py's `_persist`).
const MAX_SAVED_EXPANDED: usize = 400;
const MAX_SAVED_COLLAPSED: usize = 200;
/// app.py keeps this much of the search text for a repaint.
const MAX_FIND_QUERY_CHARS: usize = 200;

/// What the host remembers between calls from the page: app.py's `Viewer` fields.
struct State {
    /// Open documents (tabs), canonical; `active` indexes it. None open is the Start tab.
    docs: Vec<PathBuf>,
    /// Each tab's Back and Forward lists, in step with `docs`.
    history: Vec<History>,
    active: usize,
    style: String,
    font: String,
    zoom: f64,
    fit: bool,
    csv_align: bool,
    /// Kept for the session only, so a repaint keeps the search.
    find_query: String,
    sidebar_visible: bool,
    sidebar_width: i64,
    docs_height: i64,
    panes: Map<String, Value>,
    doc_collapsed: HashSet<PathBuf>,
    /// Node keys of expanded computer-tree folders.
    expanded: HashSet<String>,
    /// The computer tree's roots, built once: they must not move while the reader browses.
    roots: Vec<FsNode>,
    prefs: Prefs,
    /// Where prefs are saved; `None` keeps tests off the person's own prefs.
    prefs_path: Option<PathBuf>,
    /// The page being served, its number and its bridge key.
    page: String,
    page_no: u64,
    key: String,
    /// The last tab id handed out.
    last_tab_id: u64,
    /// Asks the person a yes/no question; a fixed answer in tests.
    ask: fn(&str) -> bool,
    /// The file dialog: chosen paths, starting in the given folder.
    pick: fn(Option<&Path>) -> Vec<PathBuf>,
    /// Rendered documents by path, modification time, length and CSV alignment
    /// (documents.py's `_DOC_CACHE`): a tab switch or a sidebar change does not read again.
    docs_cache: Lru<(PathBuf, FileState, bool), Arc<DocParts>>,
    /// Each watched document as it was when last shown (app.py's `_mtimes`).
    shown_state: HashMap<PathBuf, FileState>,
    /// Documents changed on disk since they were shown, in a background tab (app.py's `_stale`).
    stale: HashSet<PathBuf>,
    /// The page on screen, as far as load results tell: what a failed load returns to.
    checkpoint: Checkpoint,
    /// Pages built whose load result has not come yet, oldest first.
    pending: VecDeque<Pending>,
    /// Watch changes made since the last page was built; the next page carries them.
    unpainted: Vec<WatchMod>,
    /// Diagrams are drawn (`--no-mermaid` clears it; app.py's `mermaid_enabled`).
    mermaid: bool,
    /// A page found no mermaid.js and waits for the download (app.py's `_mermaid_missing`).
    mermaid_missing: bool,
    /// The one repaint for mermaid.js has happened (app.py's `_mermaid_repainted`).
    mermaid_repainted: bool,
    /// Whether a verified local mermaid.js exists; fixed in tests.
    has_mermaid: fn() -> bool,
}

/// A change to the watcher's records (`shown_state`, `stale`).
#[derive(Debug, Clone)]
enum WatchMod {
    /// A page shows the file, in this state when it could be read.
    Shown(PathBuf, Option<FileState>),
    /// The file changed in a background tab: recorded and marked stale.
    Changed(PathBuf, FileState),
    /// Its last tab closed.
    Closed(PathBuf),
}

impl WatchMod {
    fn apply(&self, states: &mut HashMap<PathBuf, FileState>, stale: &mut HashSet<PathBuf>) {
        match self {
            WatchMod::Shown(path, now) => {
                if let Some(now) = now {
                    states.insert(path.clone(), *now);
                }
                stale.remove(path);
            }
            WatchMod::Changed(path, now) => {
                states.insert(path.clone(), *now);
                stale.insert(path.clone());
            }
            WatchMod::Closed(path) => {
                states.remove(path);
                stale.remove(path);
            }
        }
    }
}

/// The page on screen: its bridge key, its tab (`History::id`, `None` for the Start page)
/// and the watcher's records as that page shows them.
#[derive(Debug, Default)]
struct Checkpoint {
    key: String,
    shown: Option<u64>,
    states: HashMap<PathBuf, FileState>,
    stale: HashSet<PathBuf>,
}

/// A page built and not yet known to have loaded: its key and tab, and the watch changes it
/// shows.
#[derive(Debug)]
struct Pending {
    page_no: u64,
    key: String,
    shown: Option<u64>,
    mods: Vec<WatchMod>,
}

/// Load results that never come (dropped while a dialog holds the state) must not pile up.
const MAX_PENDING: usize = 64;

/// Rendered documents kept, as documents.py's `_DOC_CACHE_LIMIT`.
const DOC_CACHE_LIMIT: usize = 32;

fn canon(path: &Path) -> PathBuf {
    dunce::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

fn file_name(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    )
}

fn hex_rgba(hex: &str) -> (u8, u8, u8, u8) {
    let byte = |i: usize| {
        hex.get(i..i + 2)
            .and_then(|h| u8::from_str_radix(h, 16).ok())
            .unwrap_or(255)
    };
    (byte(1), byte(3), byte(5), 255)
}

impl State {
    fn new(prefs: Prefs, prefs_path: Option<PathBuf>) -> Self {
        let int = |key: &str, default: i64| {
            prefs
                .get(key)
                .and_then(Value::as_i64)
                .filter(|n| *n != 0)
                .unwrap_or(default)
        };
        let doc_collapsed = prefs
            .get("doc_collapsed")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .map(|p| canon(Path::new(p)))
                    .collect()
            })
            .unwrap_or_default();
        // Keys without a root were saved by an older version: dropped rather than guessed at.
        let expanded = prefs
            .get("expanded")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .filter(|k| k.contains(KEY_SEP))
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        State {
            docs: Vec::new(),
            history: Vec::new(),
            active: 0,
            style: resolve_style(None, &prefs).to_string(),
            font: resolve_font(None, &prefs).to_string(),
            zoom: 1.0,
            fit: prefs.get("fit").and_then(Value::as_bool).unwrap_or(true),
            csv_align: resolve_csv_aligned(&prefs),
            find_query: String::new(),
            sidebar_visible: prefs
                .get("sidebar")
                .and_then(Value::as_bool)
                .unwrap_or(true),
            sidebar_width: int("sidebar_width", 264),
            docs_height: int("docs_height", 220),
            panes: prefs
                .get("panes")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default(),
            doc_collapsed,
            expanded,
            roots: Vec::new(),
            prefs,
            prefs_path,
            page: String::new(),
            page_no: 0,
            key: String::new(),
            last_tab_id: 0,
            ask: |_| false,
            pick: |_| Vec::new(),
            docs_cache: Lru::new(DOC_CACHE_LIMIT),
            shown_state: HashMap::new(),
            stale: HashSet::new(),
            checkpoint: Checkpoint::default(),
            pending: VecDeque::new(),
            unpainted: Vec::new(),
            mermaid: true,
            mermaid_missing: false,
            mermaid_repainted: false,
            has_mermaid: || crate::assets::mermaid_script().is_some(),
        }
    }

    fn current(&self) -> Option<&PathBuf> {
        self.docs.get(self.active)
    }

    /// A new tab's history, under an id no other tab has had.
    fn new_tab(&mut self) -> History {
        self.last_tab_id = self.last_tab_id.wrapping_add(1);
        let mut tab = History::default();
        tab.id = self.last_tab_id;
        tab
    }

    /// Adds `path` to the open documents unless it is already there, and returns its index.
    /// Paints nothing, so start-up can register every path and paint once.
    fn register(&mut self, path: &Path) -> usize {
        // Canonical, so a file reached by two spellings is one document.
        let path = canon(path);
        match self.docs.iter().position(|d| *d == path) {
            Some(i) => i,
            None => {
                self.docs.push(path);
                let tab = self.new_tab();
                self.history.push(tab);
                self.docs.len() - 1
            }
        }
    }

    /// Opens `path` in a new tab after the active one, or focuses the tab that has it.
    fn open_tab(&mut self, path: &Path) -> UiEvent {
        self.insert_tab(path);
        self.paint()
    }

    /// Opens files handed off by another launch, each in a tab, with one paint.
    fn open_tabs(&mut self, paths: &[PathBuf]) -> UiEvent {
        for path in paths {
            self.insert_tab(path);
        }
        self.paint()
    }

    /// `open_tab` without the paint, so several files can be opened with one.
    fn insert_tab(&mut self, path: &Path) {
        let path = canon(path);
        if let Some(i) = self.docs.iter().position(|d| *d == path) {
            self.active = i;
        } else if self.docs.is_empty() {
            self.docs.push(path);
            self.history = vec![self.new_tab()];
            self.active = 0;
        } else {
            let at = (self.active + 1).min(self.docs.len());
            self.docs.insert(at, path);
            let tab = self.new_tab();
            self.history.insert(at.min(self.history.len()), tab);
            self.active = at;
        }
    }

    /// Points the active tab at `path`, the one it showed going on its Back list (app.py's
    /// `show`).
    fn show(&mut self, path: &Path) -> UiEvent {
        let path = canon(path);
        match self.docs.get_mut(self.active) {
            Some(slot) => {
                if let Some(h) = self.history.get_mut(self.active) {
                    h.visit(slot, &path);
                }
                *slot = path;
            }
            None => {
                self.docs.push(path);
                let tab = self.new_tab();
                self.history.push(tab);
                self.active = self.docs.len() - 1;
            }
        }
        self.paint()
    }

    /// Moves the active tab one step back or forward in its history (app.py's `go_back` and
    /// `go_forward`). Nothing to go to paints nothing. A document that has gone since gets the
    /// "File not found" page, as any other.
    fn go(&mut self, back: bool) -> Option<UiEvent> {
        let slot = self.docs.get_mut(self.active)?;
        let h = self.history.get_mut(self.active)?;
        *slot = if back { h.back(slot) } else { h.forward(slot) }?;
        Some(self.paint())
    }

    fn can_go_back(&self) -> bool {
        self.history
            .get(self.active)
            .is_some_and(History::can_go_back)
    }

    fn tab_infos(&self) -> Vec<TabInfo> {
        if self.docs.is_empty() {
            return vec![TabInfo {
                title: "Start".into(),
                path: String::new(),
                stale: false,
            }];
        }
        self.docs
            .iter()
            .map(|d| TabInfo {
                title: file_name(d),
                path: d.to_string_lossy().into_owned(),
                stale: self.stale.contains(d),
            })
            .collect()
    }

    fn sidebar(&self) -> Sidebar {
        Sidebar {
            visible: self.sidebar_visible,
            width: self.sidebar_width,
            docs_height: self.docs_height,
            panes: self.panes.clone(),
            docs: build_doc_tree(&self.docs, self.active, &self.stale, &self.doc_collapsed),
            files: build_fs_tree(&self.roots, &self.expanded),
        }
    }

    /// The parts of the document at `path` (a regular file), from the cache when the file has
    /// not changed since (documents.py's `document_parts`).
    fn parts(&mut self, path: &Path) -> std::io::Result<Arc<DocParts>> {
        // Taken before the read: a change during it gives the next paint another key.
        let key = (path.to_path_buf(), FileState::inspect(path), self.csv_align);
        if let Some(hit) = self.docs_cache.get(&key) {
            return Ok(hit);
        }
        let parts = Arc::new(document_parts(path, self.csv_align)?);
        // Without a modification time a change could not be seen: nothing is kept.
        if key.1.modified.is_some() {
            self.docs_cache.put(key, Arc::clone(&parts));
        }
        Ok(parts)
    }

    /// The page for the active tab (app.py's `_page_for`). Never fails: a bad document gets
    /// an error page.
    fn page_for(&mut self) -> String {
        let loaded = self.current().cloned().map(|path| {
            let shown = path.display().to_string();
            let parts = match std::fs::metadata(&path) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    Err(("File not found", shown))
                }
                Err(e) => Err(("Cannot read this file", e.to_string())),
                Ok(m) if m.is_dir() => Err(("That is a folder", shown)),
                // Reading a FIFO or a device would block forever.
                Ok(m) if !m.is_file() => Err(("Not a regular file", shown)),
                Ok(_) => self
                    .parts(&path)
                    .map_err(|e| ("Cannot read this file", e.to_string())),
            };
            (path, parts)
        });
        let tabs = self.tab_infos();
        let sidebar = self.sidebar();
        let view = View {
            style: &self.style,
            font: &self.font,
            zoom: self.zoom,
            fit: self.fit,
            scroll: self.history.get(self.active).map_or(0.0, |h| h.scroll),
            can_go_back: self.can_go_back(),
            tabs: &tabs,
            active_tab: self.active,
            sidebar: &sidebar,
            csv_align: self.csv_align,
            find_query: &self.find_query,
        };
        match loaded {
            None => render_welcome(&view),
            // As app.py: the diagrams' source stays on the page as text.
            Some((path, Ok(parts))) if !self.mermaid => {
                let parts = crate::viewer::DocParts {
                    with_mermaid: false,
                    ..(*parts).clone()
                };
                render_document(&path, &parts, &view)
            }
            Some((path, Ok(parts))) => render_document(&path, &parts, &view),
            Some((_, Err((title, message)))) => render_error(title, &message, &view),
        }
    }

    fn title(&self) -> String {
        let extra = if self.docs.len() > 1 {
            format!(" [{}]", self.docs.len())
        } else {
            String::new()
        };
        match self.current() {
            Some(p) => format!("{} - {APP_NAME}{extra}", file_name(p)),
            None => format!("{APP_NAME}{extra}"),
        }
    }

    /// Rebuilds the page for the active tab under a new number and bridge key, so the page
    /// on screen loses access (app.py's `_paint` and `_stage`).
    fn paint(&mut self) -> UiEvent {
        // What the watcher compares against: the file as shown now (app.py's `_paint`).
        if let Some(path) = self.current().cloned() {
            let now = FileState::inspect(&path);
            self.record(WatchMod::Shown(path, now.modified.is_some().then_some(now)));
        }
        self.page = self.page_for();
        self.page_no += 1;
        // No randomness leaves the key empty, which no call matches: the page has no bridge.
        self.key = token(32).unwrap_or_default();
        if self.pending.len() >= MAX_PENDING {
            // Its result was lost: what it changed is reported again if it matters.
            self.pending.pop_front();
        }
        self.pending.push_back(Pending {
            page_no: self.page_no,
            key: self.key.clone(),
            shown: self.history.get(self.active).map(|h| h.id),
            mods: std::mem::take(&mut self.unpainted),
        });
        UiEvent::Load {
            url: page_url(self.page_no, &self.key),
            title: self.title(),
            background: hex_rgba(style_bg(&self.style)),
            page_no: self.page_no,
        }
    }

    /// The page found no mermaid.js (app.py's `mermaid_missing`): repaint once if a local
    /// copy exists now, else wait for `mermaid_arrived`.
    fn mermaid_missing(&mut self) -> Option<UiEvent> {
        if self.mermaid_repainted {
            return None;
        }
        if !(self.has_mermaid)() {
            self.mermaid_missing = true;
            return None;
        }
        self.mermaid_repainted = true;
        Some(self.paint())
    }

    /// The background download finished (app.py's `mermaid_arrived`): repaint only a page
    /// that needed it, and only once.
    fn mermaid_arrived(&mut self) -> Option<UiEvent> {
        if !self.mermaid_missing || self.mermaid_repainted || !(self.has_mermaid)() {
            return None;
        }
        self.mermaid_missing = false;
        self.mermaid_repainted = true;
        Some(self.paint())
    }

    /// Changes the watcher's records now; the next page built carries the change.
    fn record(&mut self, change: WatchMod) {
        change.apply(&mut self.shown_state, &mut self.stale);
        self.unpainted.push(change);
    }

    /// Page `page_no` loaded: it is on screen now, and any older page still pending never
    /// will be.
    fn load_succeeded(&mut self, page_no: u64) {
        let Some(at) = self.pending.iter().position(|p| p.page_no == page_no) else {
            return;
        };
        // Older pages still pending lost their result: what they changed is not counted as
        // shown, so a failure later reports it again rather than hiding it.
        let mut older = self.pending.drain(..=at);
        let Some(page) = older.next_back() else {
            return;
        };
        let checkpoint = &mut self.checkpoint;
        for change in &page.mods {
            change.apply(&mut checkpoint.states, &mut checkpoint.stale);
        }
        checkpoint.key = page.key;
        checkpoint.shown = page.shown;
    }

    /// Page `page_no` did not load. Everything goes back to what the page on screen holds
    /// plus what the pages still to load change: the newest of those, else the checkpoint,
    /// gives the bridge key and the tab, so the visible page's calls keep working on what it
    /// shows, and a change no page showed is reported again. A tab closed meanwhile cannot
    /// come back; the active one stays.
    fn load_failed(&mut self, page_no: u64) {
        let Some(at) = self.pending.iter().position(|p| p.page_no == page_no) else {
            return;
        };
        self.pending.remove(at);
        let mut states = self.checkpoint.states.clone();
        let mut stale = self.checkpoint.stale.clone();
        let changes = self.pending.iter().flat_map(|p| &p.mods);
        for change in changes.chain(&self.unpainted) {
            change.apply(&mut states, &mut stale);
        }
        self.shown_state = states;
        self.stale = stale;
        let (key, shown) = match self.pending.back() {
            Some(p) => (p.key.clone(), p.shown),
            None => (self.checkpoint.key.clone(), self.checkpoint.shown),
        };
        self.key = key;
        // By tab id, not path: two tabs can show the same document.
        if let Some(i) = shown.and_then(|id| self.history.iter().position(|h| h.id == id)) {
            self.active = i;
        }
    }

    /// Saves the view state (app.py's `_persist`).
    fn persist(&mut self) {
        let mut expanded: Vec<&String> = self.expanded.iter().take(MAX_SAVED_EXPANDED).collect();
        expanded.sort();
        let mut collapsed: Vec<String> = self
            .doc_collapsed
            .iter()
            .take(MAX_SAVED_COLLAPSED)
            .map(|p| p.to_string_lossy().into_owned())
            .collect();
        collapsed.sort();
        let zoom = (self.zoom * 10_000.0).round() / 10_000.0;
        let updates = json!({
            "style": self.style, "style_default": DEFAULT_STYLE,
            "zoom": zoom, "fit": self.fit,
            "font": self.font, "csv_align": self.csv_align,
            "sidebar": self.sidebar_visible, "sidebar_width": self.sidebar_width,
            "docs_height": self.docs_height, "panes": self.panes,
            "expanded": expanded, "doc_collapsed": collapsed,
        });
        if let Value::Object(map) = updates {
            self.prefs.extend(map);
        }
        if let Some(path) = &self.prefs_path {
            save_prefs(path, &self.prefs);
        }
    }

    /// The local path a link points at, resolved against the active document's folder, or
    /// `None` for what is not a local path (`open_link` does the rest).
    fn link_path(&self, href: &str) -> Option<PathBuf> {
        let base = match self.current().and_then(|p| p.parent()) {
            Some(dir) => dir.to_path_buf(),
            None => std::env::current_dir().unwrap_or_default(),
        };
        local_path_from_href(href, &base)
    }

    /// Expands the computer tree down to the active document under every root holding it.
    fn reveal_current(&mut self) -> bool {
        let Some(path) = self.current().cloned() else {
            return false;
        };
        for root in &self.roots {
            let root_path = Path::new(&root.path);
            if !is_under(&path, root_path) {
                continue;
            }
            let id = root.root.as_deref().unwrap_or_default();
            let mut cursor = path.parent();
            while let Some(dir) = cursor {
                self.expanded.insert(node_key(id, &dir.to_string_lossy()));
                if same_path(dir, root_path) {
                    break;
                }
                cursor = dir.parent();
            }
        }
        self.persist();
        true
    }

    fn select_tab(&mut self, index: i64) -> Option<UiEvent> {
        let i = usize::try_from(index).ok()?;
        if i >= self.docs.len() || i == self.active {
            return None;
        }
        self.active = i;
        Some(self.paint())
    }

    fn close_tab(&mut self, index: i64) -> Option<UiEvent> {
        let i = if index < 0 {
            self.active
        } else {
            usize::try_from(index).ok()?
        };
        // The last tab (or the Start tab) closes the window, as a browser does.
        if self.docs.len() <= 1 && i == 0 {
            return Some(UiEvent::Quit);
        }
        if i >= self.docs.len() {
            return None;
        }
        let gone = self.docs.remove(i);
        if i < self.history.len() {
            self.history.remove(i);
        }
        if !self.docs.contains(&gone) {
            self.record(WatchMod::Closed(gone));
        }
        if self.active > i || self.active >= self.docs.len() {
            self.active = self.active.saturating_sub(1);
        }
        Some(self.paint())
    }

    fn step_tab(&mut self, forward: bool) -> Option<UiEvent> {
        let n = self.docs.len();
        if n == 0 {
            return None;
        }
        let next = if forward {
            (self.active + 1) % n
        } else {
            (self.active + n - 1) % n
        };
        self.select_tab(i64::try_from(next).ok()?)
    }

    /// Opens the files chosen in the file dialog (app.py's `pick_file`).
    fn picked(&mut self, chosen: &[PathBuf], new_tab: bool) -> (Value, Option<UiEvent>) {
        let Some(first) = chosen.first().cloned() else {
            return (Value::Null, None);
        };
        let event = if new_tab || chosen.len() > 1 || self.current().is_some() {
            // Only the last page is ever seen: one paint, not one per file.
            for path in chosen {
                self.insert_tab(path);
            }
            self.paint()
        } else {
            self.show(&first)
        };
        (json!(first.to_string_lossy()), Some(event))
    }

    /// The open documents to watch, each once, with their state when last shown. A tab never
    /// shown is not watched: it reads the file when it is selected.
    fn watched(&self) -> Vec<(PathBuf, FileState)> {
        let mut seen = HashSet::new();
        self.docs
            .iter()
            .filter(|d| seen.insert(*d))
            .filter_map(|d| Some((d.clone(), *self.shown_state.get(d)?)))
            .collect()
    }

    /// `path` changed on disk to `now` (app.py's `_watch_loop`). The active tab reloads with
    /// its scroll position kept: the page is asked to call `refresh`, so the bridge reports the
    /// position first. A background tab is marked stale and the page repainted to show its
    /// dot; it reads the file again when selected. If the page never calls back (it was being
    /// replaced), the state is unchanged and the next poll asks again.
    fn file_changed(&mut self, path: &Path, now: FileState) -> Option<UiEvent> {
        if self.shown_state.get(path) == Some(&now) || !self.docs.iter().any(|d| d == path) {
            return None;
        }
        self.docs_cache.retain(|(p, _, _)| p != path);
        if self.current().map(PathBuf::as_path) == Some(path) {
            let key = serde_json::to_string(&self.key).unwrap_or_default();
            return Some(UiEvent::Eval(format!(
                "window.pywebview.api.dispatch({key}, \"refresh\", []).catch(function () {{}});"
            )));
        }
        self.record(WatchMod::Changed(path.to_path_buf(), now));
        Some(self.paint())
    }

    fn list_dir(path: &str) -> Value {
        let target = Path::new(path);
        let denied = json!({"path": path, "entries": [], "more": 0, "denied": true});
        // A path from the page must not make this PC sign in to another host.
        if is_network_path(target) || !target.is_dir() {
            return denied;
        }
        match dir_entries(target) {
            Ok((entries, more)) => {
                json!({"path": path, "entries": entries, "more": more, "denied": false})
            }
            Err(_) => denied,
        }
    }
}

/// The value at `i`, or `None` when it is missing or null.
fn opt(args: &[Value], i: usize) -> Option<&Value> {
    args.get(i).filter(|v| !v.is_null())
}

fn text<'a>(method: &str, args: &'a [Value], i: usize) -> Result<&'a str, String> {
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
fn handle_call(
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

/// A zoom clamped to ZOOM_STEPS; a non-finite one (`setZoom(inf)` would stop the page's
/// script) is 1.0.
fn clamp_zoom(zoom: f64) -> f64 {
    let (lo, hi) = (
        ZOOM_STEPS.first().copied().unwrap_or(1.0),
        ZOOM_STEPS.last().copied().unwrap_or(1.0),
    );
    if zoom.is_finite() && zoom > 0.0 {
        zoom.clamp(lo, hi)
    } else {
        1.0
    }
}

/// A scroll position from the page: a fraction of the scrollable height (viewer.js's
/// `__mdv_scroll`), so anything outside 0..=1 is clamped and a non-finite one is the top.
fn clamp_scroll(fraction: f64) -> f64 {
    if fraction.is_finite() {
        fraction.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

/// `--zoom`, else the remembered zoom, else 1.0, clamped (cli.py).
fn initial_zoom(zoom: Option<f64>, prefs: &Prefs) -> f64 {
    clamp_zoom(
        zoom.filter(|z| *z != 0.0)
            .or_else(|| prefs.get("zoom").and_then(Value::as_f64))
            .unwrap_or(1.0),
    )
}

/// Registers the command-line files as documents and returns the folder the explorer starts at:
/// the first directory given, else the folder common to the documents (app.py's `fs_anchor`).
fn register_startup_paths(state: &mut State, paths: &[PathBuf]) -> Option<PathBuf> {
    let mut first_dir = None;
    for p in paths {
        if p.is_dir() {
            first_dir.get_or_insert_with(|| canon(p));
        } else {
            state.register(p);
        }
    }
    first_dir.or_else(|| documents_anchor(&state.docs))
}

/// Runs a call from the page. Calls from a page other than the one on screen (a stale key,
/// or none) are refused, as py-md-view's `dispatch` does.
fn answer(state: &Mutex<State>, msg: &IpcMessage) -> (Result<Value, String>, Option<UiEvent>) {
    // A dialog shown on this thread while the state is held pumps messages: waiting would
    // deadlock. Dialogs run in `dialog_call` without the state, so this is a backstop. Anything
    // else (a protocol worker copying the page) holds the state only briefly: wait for it.
    if IN_MODAL.with(Cell::get) {
        return (Err("busy".to_string()), None);
    }
    // The guard is dropped at the end of this statement, before any dialog.
    let done = match state.lock() {
        Ok(mut s) if key_matches(&msg.key, &s.key) => match msg.method.as_str() {
            "open_path" | "pick_file" | "new_tab" => None,
            _ => Some(handle_call(&mut s, &msg.method, &msg.args)),
        },
        Ok(_) => return (Err("stale page".to_string()), None),
        Err(_) => return (Err("state poisoned".to_string()), None),
    };
    match done.unwrap_or_else(|| dialog_call(state, &msg.method, &msg.args)) {
        Ok((value, event)) => (Ok(value), event),
        Err(e) => (Err(e), None),
    }
}

/// The calls that may show a dialog. The state is not held while one is up, so the watcher,
/// the protocol and other launches keep going (app.py shows them from pywebview's call
/// thread, not the UI thread). What the answer leads to acts on the state as it is then.
fn dialog_call(
    state: &Mutex<State>,
    method: &str,
    args: &[Value],
) -> Result<(Value, Option<UiEvent>), String> {
    let lock = || state.lock().map_err(|_| "state poisoned".to_string());
    match method {
        "open_path" => {
            let href = text(method, args, 0)?;
            let (path, ask) = {
                let s = lock()?;
                (s.link_path(href), s.ask)
            };
            match path {
                Some(path) => open_link(&path, ask, |p| Ok(lock()?.show(p))),
                None => Ok((json!(false), None)),
            }
        }
        "pick_file" | "new_tab" => {
            let (start, pick) = {
                let s = lock()?;
                let start = s.current().and_then(|p| p.parent()).map(Path::to_path_buf);
                (start, s.pick)
            };
            let chosen = pick(start.as_deref());
            if chosen.is_empty() {
                return Ok((Value::Null, None));
            }
            Ok(lock()?.picked(&chosen, method == "new_tab"))
        }
        other => Err(format!("unknown method {other}")),
    }
}

/// Opens a link target: viewable files in the window (`show`), anything else via the OS after
/// asking (app.py's `open_path`).
fn open_link(
    path: &Path,
    ask: fn(&str) -> bool,
    show: impl FnOnce(&Path) -> Result<UiEvent, String>,
) -> Result<(Value, Option<UiEvent>), String> {
    // Before any access: a document must not make this PC sign in to another computer just
    // because the reader clicked a link.
    if is_network_path(path)
        && !ask(&format!(
            "This link reads from another computer on the network.\n\
             Windows may send your sign-in to it.\n\n{}\n\nOpen it?",
            path.display()
        ))
    {
        return Ok((json!(false), None));
    }
    let ext = suffix(path);
    // On macOS a folder with an extension may be a bundle (.app) that `open` launches.
    if path.is_dir() && !(cfg!(target_os = "macos") && !ext.is_empty()) {
        let _ = crate::links::open_path(path);
        return Ok((json!(false), None));
    }
    if is_viewable_ext(&ext) {
        return Ok((json!(true), Some(show(path)?)));
    }
    // Asked every time, as a browser does for a download: the link may be a program.
    if ask(&format!(
        "md-view cannot show {}.\n\nOpen it with its default app?\n\n{}",
        file_name(path),
        path.display()
    )) {
        let _ = crate::links::open_path(path);
    }
    Ok((json!(false), None))
}

thread_local! {
    /// Whether this thread is showing a native dialog (see `answer`).
    static IN_MODAL: Cell<bool> = const { Cell::new(false) };
}

/// Runs `show`, a native dialog, with `IN_MODAL` set.
fn modal<T>(show: impl FnOnce() -> T) -> T {
    let outer = IN_MODAL.with(|m| m.replace(true));
    let result = show();
    IN_MODAL.with(|m| m.set(outer));
    result
}

/// Locks the state for the event loop. None while a dialog on this thread holds it: the dialog
/// pumps the event loop, and locking again on the same thread would deadlock.
fn lock_unless_modal(state: &Mutex<State>) -> Option<MutexGuard<'_, State>> {
    if IN_MODAL.with(Cell::get) {
        return None;
    }
    state.lock().ok()
}

/// Handles a close or quit: saves the view state and says whether to exit. A close while a
/// dialog is open is ignored, so the dialog's caller finishes with the state first.
fn close_requested(state: &Mutex<State>) -> bool {
    if IN_MODAL.with(Cell::get) {
        return false;
    }
    if let Ok(mut s) = state.lock() {
        s.persist();
    }
    true
}

/// Runs a call from the page and settles its promise, then does what the call asked.
fn dispatch(state: &Mutex<State>, proxy: &EventLoopProxy<UiEvent>, body: &str) {
    let Some(msg) = parse_message(body) else {
        return;
    };
    let (result, event) = answer(state, &msg);
    let _ = proxy.send_event(UiEvent::Eval(reply_script(&msg.key, msg.id, &result)));
    if let Some(event) = event {
        let _ = proxy.send_event(event);
    }
}

fn respond(status: u16, mime: &str, body: Vec<u8>) -> Response<Cow<'static, [u8]>> {
    Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, mime)
        .header(header::CACHE_CONTROL, "no-store")
        .header("X-Content-Type-Options", "nosniff")
        .body(Cow::<'static, [u8]>::Owned(body))
        .unwrap_or_else(|_| Response::new(Cow::Borrowed(&[][..])))
}

/// What the protocol answers for `request_path`: the current page, or a file under the folder
/// of any open document, as open at request time.
fn serve(state: &Mutex<State>, request_path: &str) -> Response<Cow<'static, [u8]>> {
    let refused = |r: Refusal| respond(r.status(), "text/plain", Vec::new());
    if let Some(n) = page_number(request_path) {
        let page = state
            .lock()
            .ok()
            .filter(|s| s.page_no == n)
            .map(|s| s.page.clone().into_bytes());
        return match page {
            Some(html) => respond(200, "text/html; charset=utf-8", html),
            None => refused(Refusal::NotFound),
        };
    }
    if request_path == MERMAID_PATH {
        // Read and hash-checked again here, so a copy swapped after the page was built is refused.
        return match crate::assets::mermaid_script() {
            Some(js) => respond(200, "text/javascript; charset=utf-8", js),
            None => refused(Refusal::NotFound),
        };
    }
    let Some(requested) = path_from_request(request_path) else {
        return refused(Refusal::NotFound);
    };
    let mut roots: Vec<PathBuf> = Vec::new();
    if let Ok(s) = state.lock() {
        for dir in s.docs.iter().filter_map(|d| d.parent()) {
            if !roots.iter().any(|r| r == dir) {
                roots.push(dir.to_path_buf());
            }
        }
    }
    let file = served_file_in(&requested, &roots).and_then(|(real, f)| {
        Ok((
            read_served(&real, f, MAX_SERVED_BYTES)?,
            content_type(&real),
        ))
    });
    match file {
        Ok((bytes, mime)) => respond(200, mime, bytes),
        Err(r) => refused(r),
    }
}

/// Threads reading files for the protocol, and how many requests may wait for them: beyond
/// that a request is refused (503) instead of costing a thread and a read buffer each. The page
/// has its own worker, so a document's images never hold the next page back.
const FILE_WORKERS: usize = 4;
const FILE_QUEUE: usize = 256;
const PAGE_QUEUE: usize = 8;
/// Calls from the page waiting for the call thread; beyond that one is answered "busy".
const CALL_QUEUE: usize = 64;
/// How long start-up waits for the drive letters; slower drives are added when they answer.
const DRIVE_WAIT: std::time::Duration = std::time::Duration::from_millis(250);

/// Whether the page numbered `page` is newer than `last`, the last one loaded, and so becomes
/// it. Pages are built on several threads (calls, watcher, other launches), so their loads can
/// arrive out of order; an older one is no longer served and must not replace a newer one.
fn newer_page(last: &mut u64, page: u64) -> bool {
    let newer = page > *last;
    if newer {
        *last = page;
    }
    newer
}

/// Starts `workers` threads that run `work` on each job sent to the returned queue, which
/// holds at most `bound` waiting jobs. A thread the OS refuses is an error, not a panic.
fn spawn_workers<J: Send + 'static>(
    name: &str,
    workers: usize,
    bound: usize,
    work: impl Fn(J) + Send + Clone + 'static,
) -> std::io::Result<SyncSender<J>> {
    let (queue, jobs) = sync_channel::<J>(bound);
    let jobs = Arc::new(Mutex::new(jobs));
    for i in 0..workers {
        let (jobs, work) = (Arc::clone(&jobs), work.clone());
        std::thread::Builder::new()
            .name(format!("{name}-{i}"))
            .spawn(move || loop {
                // The lock is released at the end of this statement, before the work runs.
                let job = match jobs.lock() {
                    Ok(jobs) => jobs.recv(),
                    Err(_) => return,
                };
                match job {
                    Ok(job) => work(job),
                    Err(_) => return, // the queue is gone: the window closed
                }
            })?;
    }
    Ok(queue)
}

/// Starts the thread that polls the open files every POLL and applies each change that held
/// still (app.py's `_watch_loop`), here rather than on the UI thread: a repaint may render.
/// It stops when the returned sender sends or is dropped, or when the event loop is gone.
fn spawn_watcher(
    state: Arc<Mutex<State>>,
    proxy: EventLoopProxy<UiEvent>,
) -> std::io::Result<Sender<()>> {
    let (stop, stopped) = channel::<()>();
    std::thread::Builder::new()
        .name("mdview-watch".into())
        .spawn(move || {
            while let Err(RecvTimeoutError::Timeout) = stopped.recv_timeout(POLL) {
                // The lock is held only to copy the list: the file checks run without it.
                let watched = match state.lock() {
                    Ok(s) => s.watched(),
                    Err(_) => return,
                };
                for (path, now) in poll(&watched, FileState::inspect, || std::thread::sleep(SETTLE))
                {
                    let event = match state.lock() {
                        Ok(mut s) => s.file_changed(&path, now),
                        Err(_) => return,
                    };
                    if event.is_some_and(|e| proxy.send_event(e).is_err()) {
                        return;
                    }
                }
            }
        })?;
    Ok(stop)
}

/// Whether a document asks for mermaid.js (cli.py's `wants_mermaid`).
fn wants_mermaid(path: &Path) -> bool {
    match classify(path) {
        Kind::Mermaid => true,
        // Only a regular file is read: opening a FIFO waits for a writer.
        Kind::Markdown => {
            path.is_file() && read_text(path).is_ok_and(|t| t.to_lowercase().contains("mermaid"))
        }
        _ => false,
    }
}

/// When a start-up document wants mermaid.js and no verified copy exists, downloads it
/// quietly, then repaints a page that found none (cli.py's `fetch_then_repaint`). This launch
/// meanwhile loads the CDN copy, so a network that drops the CDN never holds the window back.
fn spawn_mermaid_fetch(
    state: Arc<Mutex<State>>,
    proxy: EventLoopProxy<UiEvent>,
    paths: Vec<PathBuf>,
) {
    let fetch = move || {
        if crate::assets::mermaid_script().is_some() || !paths.iter().any(|p| wants_mermaid(p)) {
            return;
        }
        if !fetch_mermaid(false, BACKGROUND_FETCH_TIMEOUT, &mut |_| {}) {
            return;
        }
        // Waits while a dialog holds the state, as the single-instance listener does.
        if let Some(load) = state.lock().ok().and_then(|mut s| s.mermaid_arrived()) {
            let _ = proxy.send_event(load);
        }
    };
    // No thread, no download: this launch keeps the CDN copy.
    let _ = std::thread::Builder::new()
        .name("mdview-mermaid".into())
        .spawn(fetch);
}

/// Whether a refused link goes to the system browser: web pages only, never file: or script URLs.
fn is_web_url(url: &str) -> bool {
    url.split_once(':').is_some_and(|(scheme, _)| {
        scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https")
    })
}

fn open_externally(url: &str) {
    if is_web_url(url) && !is_our_page(url) {
        let _ = open::that_detached(url);
    }
}

fn ask_yes_no(question: &str) -> bool {
    modal(|| {
        rfd::MessageDialog::new()
            .set_title(APP_NAME)
            .set_description(question)
            .set_buttons(rfd::MessageButtons::YesNo)
            .show()
    }) == rfd::MessageDialogResult::Yes
}

fn pick_files(start: Option<&Path>) -> Vec<PathBuf> {
    let mut dialog = rfd::FileDialog::new()
        .add_filter(
            "Viewable files",
            &[
                "md", "markdown", "mmd", "mermaid", "svg", "png", "jpg", "jpeg", "gif", "webp",
                "bmp", "csv", "tsv", "tab",
            ],
        )
        .add_filter("Markdown", &["md", "markdown", "mdown", "mkd"])
        .add_filter("Mermaid", &["mmd", "mermaid"])
        .add_filter(
            "Images",
            &["png", "jpg", "jpeg", "gif", "webp", "bmp", "ico", "svg"],
        )
        .add_filter("CSV", &["csv", "tsv", "tab"])
        .add_filter("All files", &["*"]);
    if let Some(dir) = start {
        dialog = dialog.set_directory(dir);
    }
    modal(|| dialog.pick_files()).unwrap_or_default()
}

/// Starts the listener later launches hand their files to (cli.py), in the launch that owns
/// the lock only. Another window (`--new-window`, no files while one runs, a path the hand-off
/// cannot carry) would replace the owner's record and delete it on close, while the owner
/// still holds the lock: later launches would then wait for ever.
fn serve_hand_offs(
    dir: &Path,
    owner: &mut Option<Owner>,
    open: impl Fn(Vec<PathBuf>) + Send + 'static,
) -> Option<InstanceServer> {
    owner.as_ref()?;
    match InstanceServer::start(dir, open) {
        Ok(server) => Some(server),
        Err(e) => {
            let _ = writeln!(
                std::io::stderr(),
                "{APP_NAME}: single-instance listener unavailable ({e})"
            );
            // Nobody can reach this window: do not keep later launches waiting for it.
            drop(owner.take());
            None
        }
    }
}

/// Runs the window. `owner` is this launch's hold on the single-instance lock: it lives as
/// long as the window, since the event loop never returns.
pub fn run_host(args: Args, mut owner: Option<Owner>) -> Result<(), Box<dyn std::error::Error>> {
    let event_loop: EventLoop<UiEvent> = EventLoopBuilder::with_user_event().build();
    let proxy = event_loop.create_proxy();

    let prefs = load_prefs(&prefs_path());
    let mut state = State::new(prefs, Some(prefs_path()));
    state.style = resolve_style(args.style.as_deref(), &state.prefs).to_string();
    state.font = resolve_font(args.font.as_deref(), &state.prefs).to_string();
    state.zoom = initial_zoom(args.zoom, &state.prefs);
    state.ask = ask_yes_no;
    state.pick = pick_files;
    state.mermaid = !args.no_mermaid;
    let anchor = register_startup_paths(&mut state, &args.paths);
    let (drives, late_drives) = if cfg!(windows) {
        let (drives, late) = probe_drives(|p| p.is_dir(), DRIVE_WAIT);
        (drives, Some(late))
    } else {
        (Vec::new(), None)
    };
    state.roots = filesystem_roots(anchor.as_deref(), &drives);
    // Start where the documents live.
    if let Some(key) = state
        .roots
        .first()
        .filter(|r| r.root.as_deref() == Some("anchor"))
        .and_then(|r| r.key.clone())
    {
        state.expanded.insert(key);
    }
    // The window opens on the page's title and background; the page itself comes after.
    let (title, background) = (state.title(), hex_rgba(style_bg(&state.style)));
    let mut last_page = 0;
    let state = Arc::new(Mutex::new(state));
    if let Some(late) = late_drives {
        let (state, mut drives) = (Arc::clone(&state), drives);
        // shortcut: a slow drive shows from the next page on, not at once; a repaint just for
        // it would reload the page under the reader.
        let _ = std::thread::Builder::new()
            .name("mdview-drives".into())
            .spawn(move || {
                for letter in late {
                    drives.push(letter);
                    drives.sort_unstable();
                    let roots = filesystem_roots(anchor.as_deref(), &drives);
                    match state.lock() {
                        Ok(mut s) => s.roots = roots,
                        Err(_) => return,
                    }
                }
            });
    }

    let window = WindowBuilder::new()
        .with_title(&title)
        .with_inner_size(tao::dpi::LogicalSize::new(1100.0, 820.0))
        .with_min_inner_size(tao::dpi::LogicalSize::new(420.0, 320.0))
        .with_window_icon(crate::window::window_icon())
        .build(&event_loop)?;
    // The first page is built off the UI thread and loaded like any later one, so a slow
    // document does not hold the window back.
    {
        let (state, proxy) = (Arc::clone(&state), proxy.clone());
        std::thread::Builder::new()
            .name("mdview-first-page".into())
            .spawn(move || {
                if let Ok(load) = state.lock().map(|mut s| s.paint()) {
                    let _ = proxy.send_event(load);
                }
            })?;
    }

    // Calls from the page run in order on one thread, as pywebview's API calls run off the UI
    // thread in app.py: rendering a new document or showing a dialog never freezes the window,
    // and the page on screen stays until the next one is built.
    let calls = {
        let (state, proxy) = (Arc::clone(&state), proxy.clone());
        spawn_workers("mdview-call", 1, CALL_QUEUE, move |body: String| {
            dispatch(&state, &proxy, &body)
        })?
    };
    // Off the UI thread: a file read must not freeze the window.
    let worker = |state: &Arc<Mutex<State>>| {
        let state = Arc::clone(state);
        move |(path, responder): (String, RequestAsyncResponder)| {
            responder.respond(serve(&state, &path));
        }
    };
    let pages = spawn_workers("mdview-page", 1, PAGE_QUEUE, worker(&state))?;
    let files = spawn_workers("mdview-file", FILE_WORKERS, FILE_QUEUE, worker(&state))?;
    let ipc_proxy = proxy.clone();
    let mut web_context = crate::window::web_context(&data_dir());
    let builder = WebViewBuilder::with_web_context(&mut web_context);
    let webview = crate::window::configure(builder, args.debug)
        .with_background_color(background)
        .with_devtools(args.debug)
        // The init script, and so the host API, runs in any page this webview loads: keep it on
        // ours. Links never navigate (the viewer script cancels them), so this is a backstop.
        .with_navigation_handler(|url| {
            if is_our_page(&url) {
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
        .with_asynchronous_custom_protocol(
            SCHEME.into(),
            move |_id, request: Request<Vec<u8>>, responder: RequestAsyncResponder| {
                let path = request.uri().path().to_string();
                let queue = if page_number(&path).is_some() {
                    &pages
                } else {
                    &files
                };
                if let Err(full) = queue.try_send((path, responder)) {
                    let (TrySendError::Full((_, responder))
                    | TrySendError::Disconnected((_, responder))) = full;
                    responder.respond(respond(503, "text/plain", Vec::new()));
                }
            },
        )
        .with_ipc_handler(move |request: Request<String>| {
            if !is_our_page(&request.uri().to_string()) {
                return;
            }
            if let Err(full) = calls.try_send(request.body().clone()) {
                let (TrySendError::Full(body) | TrySendError::Disconnected(body)) = full;
                if let Some(msg) = parse_message(&body) {
                    let busy = Err("busy".to_string());
                    let reply = reply_script(&msg.key, msg.id, &busy);
                    let _ = ipc_proxy.send_event(UiEvent::Eval(reply));
                }
            }
        })
        .build(&window)
        .map_err(|e| crate::window::webview_failed(&e))?;
    let watcher = if args.no_watch {
        None
    } else {
        Some(spawn_watcher(Arc::clone(&state), proxy.clone())?)
    };

    if !args.no_mermaid {
        spawn_mermaid_fetch(Arc::clone(&state), proxy.clone(), args.paths.clone());
    }

    let open_state = Arc::clone(&state);
    let open_proxy = proxy.clone();
    let server = serve_hand_offs(&data_dir(), &mut owner, move |paths| {
        // Off the UI thread; waits while a dialog holds the state, then paints once.
        let Ok(load) = open_state.lock().map(|mut s| s.open_tabs(&paths)) else {
            return;
        };
        let _ = open_proxy.send_event(load);
        let _ = open_proxy.send_event(UiEvent::Raise);
    });

    event_loop.run(move |event, _, control_flow| {
        // wry: the context must outlive the web view.
        let _ = &web_context;
        *control_flow = ControlFlow::Wait;
        match event {
            Event::LoopDestroyed => {
                if let Some(server) = &server {
                    server.close();
                }
            }
            // Bring the window forward without touching its size, position or maximised state
            // (app.py's `_raise`); only files from another launch do this.
            Event::UserEvent(UiEvent::Raise) => {
                if window.is_minimized() {
                    window.set_minimized(false);
                }
                window.set_focus();
            }
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            }
            | Event::UserEvent(UiEvent::Quit) => {
                if close_requested(&state) {
                    if let Some(stop) = &watcher {
                        let _ = stop.send(());
                    }
                    *control_flow = ControlFlow::Exit;
                }
            }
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
            Event::UserEvent(UiEvent::Eval(script)) => {
                let _ = webview.evaluate_script(&script);
            }
            Event::UserEvent(UiEvent::Load { page_no, .. })
                if !newer_page(&mut last_page, page_no) =>
            {
                // Superseded before it loaded: its pending state goes back as a failed load's does.
                if let Some(mut s) = lock_unless_modal(&state) {
                    s.load_failed(page_no);
                }
            }
            Event::UserEvent(UiEvent::Load {
                url,
                title,
                background,
                page_no,
            }) => {
                window.set_title(&title);
                let _ = webview.set_background_color(background);
                // load_url can fail (WebView2 rejects the URL, the webview is closed). The key,
                // the active tab and the watcher's records already moved; the state returns to
                // the page still on screen, so its controls and Refresh keep working. Results
                // are dropped while a dialog holds the state; the next one settles it.
                let loaded = webview.load_url(&url);
                if let Some(mut s) = lock_unless_modal(&state) {
                    match loaded {
                        Ok(()) => s.load_succeeded(page_no),
                        Err(_) => s.load_failed(page_no),
                    }
                }
            }
            Event::UserEvent(UiEvent::ToggleFullscreen) => {
                let next = match window.fullscreen() {
                    Some(_) => None,
                    None => Some(Fullscreen::Borderless(None)),
                };
                window.set_fullscreen(next);
            }
            _ => {}
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state() -> State {
        State::new(Prefs::new(), None)
    }

    fn call(s: &mut State, method: &str, args: Value) -> Result<(Value, Option<UiEvent>), String> {
        let args = args.as_array().cloned().unwrap_or_default();
        if matches!(method, "open_path" | "pick_file" | "new_tab") {
            // As `answer` routes them: through the shared state, released during the dialog.
            let shared = Mutex::new(std::mem::replace(s, state()));
            let result = dialog_call(&shared, method, &args);
            *s = shared.into_inner().unwrap();
            return result;
        }
        handle_call(s, method, &args)
    }

    fn files(names: &[&str]) -> (tempfile::TempDir, Vec<PathBuf>) {
        let dir = tempfile::tempdir().unwrap();
        let paths = names
            .iter()
            .map(|n| {
                let p = dunce::canonicalize(dir.path()).unwrap().join(n);
                std::fs::write(&p, format!("# {n}")).unwrap();
                p
            })
            .collect();
        (dir, paths)
    }

    #[test]
    fn unknown_methods_and_wrong_argument_types_are_errors() {
        let mut s = state();
        for (method, args) in [
            ("nope", json!([])),
            ("_persist", json!([])),
            ("open_path", json!([])),
            ("open_path", json!([3])),
            ("open_external", json!([null])),
            ("select_tab", json!(["1"])),
            ("select_tab", json!([])),
            ("close_tab", json!([1.5])),
            ("list_dir", json!([{}])),
            ("set_expanded", json!(["a"])),
            ("set_doc_collapsed", json!([7])),
            ("open_from_tree", json!([true])),
            ("set_sidebar", json!(["yes"])),
            ("set_sidebar", json!([true, "wide"])),
            ("set_sidebar", json!([true, 300, []])),
            ("set_find_query", json!([5])),
            ("set_font", json!([])),
            ("save_view_prefs", json!(["zoom"])),
            ("save_view_prefs", json!([])),
        ] {
            assert!(
                call(&mut s, method, args.clone()).is_err(),
                "{method} {args}"
            );
        }
    }

    #[test]
    fn a_page_without_mermaid_is_repainted_once_when_the_copy_arrives_like_app_py() {
        let (_dir, paths) = files(&["a.md"]);
        let mut s = state();
        s.register(&paths[0]);
        s.has_mermaid = || false;
        s.paint();
        // Nothing yet: the page keeps its notice and waits.
        assert_eq!(
            call(&mut s, "mermaid_missing", json!([])).unwrap(),
            (Value::Null, None)
        );
        assert!(s.mermaid_missing);
        // A failed download (no copy) repaints nothing.
        assert_eq!(s.mermaid_arrived(), None);
        s.has_mermaid = || true;
        assert!(matches!(s.mermaid_arrived(), Some(UiEvent::Load { .. })));
        assert_eq!(s.page_no, 2);
        // Once only: a later report or arrival does not repaint again.
        assert_eq!(
            call(&mut s, "mermaid_missing", json!([])).unwrap(),
            (Value::Null, None)
        );
        assert_eq!(s.mermaid_arrived(), None);
        assert_eq!(s.page_no, 2);
    }

    #[test]
    fn a_page_that_reports_mermaid_missing_after_the_download_is_repainted_at_once() {
        let mut s = state();
        s.has_mermaid = || true;
        // No page asked: an arrival alone repaints nothing.
        assert_eq!(s.mermaid_arrived(), None);
        let (value, event) = call(&mut s, "mermaid_missing", json!([])).unwrap();
        assert_eq!(value, Value::Null);
        assert!(matches!(event, Some(UiEvent::Load { .. })));
        assert_eq!(
            call(&mut s, "mermaid_missing", json!([])).unwrap(),
            (Value::Null, None)
        );
        assert_eq!(s.page_no, 1);
    }

    #[test]
    fn no_mermaid_leaves_the_diagram_source_as_text_like_app_py() {
        let dir = tempfile::tempdir().unwrap();
        let path = dunce::canonicalize(dir.path()).unwrap().join("d.mmd");
        std::fs::write(&path, "graph TD; A-->B").unwrap();
        let mut s = state();
        s.register(&path);
        s.paint();
        assert!(s.page.contains("__mdv_mermaidReady()</script>"));
        s.mermaid = false;
        s.paint();
        assert!(!s.page.contains("__mdv_mermaidReady()"));
        assert!(s.page.contains(r#""mermaid":false"#));
        assert!(s.page.contains(r#"<pre class="mermaid""#));
        assert!(s.page.contains("graph TD; A--&gt;B"));
    }

    #[test]
    fn mermaid_is_fetched_only_for_documents_with_a_diagram_like_cli_py() {
        let dir = tempfile::tempdir().unwrap();
        let file = |name: &str, text: &str| {
            let p = dir.path().join(name);
            std::fs::write(&p, text).unwrap();
            p
        };
        assert!(wants_mermaid(&file("a.mmd", "")));
        assert!(wants_mermaid(&file(
            "b.md",
            "```Mermaid
graph TD
```"
        )));
        assert!(!wants_mermaid(&file("c.md", "# plain")));
        assert!(!wants_mermaid(&file("d.csv", "mermaid,1")));
        assert!(!wants_mermaid(dir.path()));
        assert!(!wants_mermaid(&dir.path().join("gone.md")));
    }

    #[test]
    fn links_keep_a_history_per_tab_like_app_py() {
        let (_dir, p) = files(&["a.md", "b.md", "c.md"]);
        let mut s = state();
        // Nothing to go to: no repaint, no error.
        assert_eq!(
            call(&mut s, "go_back", json!([])).unwrap(),
            (Value::Null, None)
        );
        s.open_tab(&p[0]);
        assert!(s.page.contains(r#"id="backBtn" title="Back ([)" disabled"#));
        // A link to a missing document shows the error page, and Back returns.
        let gone = p[0].with_file_name("gone.md");
        let (opened, _) = call(&mut s, "open_path", json!(["gone.md"])).unwrap();
        assert_eq!(opened, json!(true));
        assert_eq!(s.current(), Some(&gone));
        assert!(s.page.contains("File not found"));
        assert!(s.page.contains(r#"id="backBtn" title="Back ([)">"#));
        assert!(call(&mut s, "go_back", json!([])).unwrap().1.is_some());
        assert_eq!(s.current(), Some(&p[0]));
        assert!(s.page.contains(r#"id="backBtn" title="Back ([)" disabled"#));
        assert!(call(&mut s, "go_forward", json!([])).unwrap().1.is_some());
        assert_eq!(s.current(), Some(&gone));
        // A new link clears Forward; reload, the same document and other tabs record nothing.
        call(&mut s, "go_back", json!([])).unwrap();
        s.show(&p[1]);
        assert!(call(&mut s, "go_forward", json!([])).unwrap().1.is_none());
        call(&mut s, "refresh", json!([])).unwrap();
        s.show(&p[1]);
        s.open_tab(&p[2]);
        assert!(!s.can_go_back());
        call(&mut s, "select_tab", json!([0])).unwrap();
        assert!(call(&mut s, "go_back", json!([])).unwrap().1.is_some());
        assert_eq!(s.current(), Some(&p[0]));
        assert!(call(&mut s, "go_back", json!([])).unwrap().1.is_none());
        // A document deleted since is shown as not found, its history kept.
        call(&mut s, "go_forward", json!([])).unwrap();
        std::fs::remove_file(&p[1]).unwrap();
        call(&mut s, "go_back", json!([])).unwrap();
        call(&mut s, "go_forward", json!([])).unwrap();
        assert!(s.page.contains("File not found"));
        assert!(s.can_go_back());
        // Closing a tab drops its history with it.
        call(&mut s, "close_tab", json!([0])).unwrap();
        assert_eq!((s.history.len(), s.current()), (1, Some(&p[2])));
        assert!(!s.can_go_back());
    }

    /// The scroll fraction the page on screen restores.
    fn page_scroll(s: &State) -> Value {
        let start = s.page.find("\"scroll\":").unwrap() + "\"scroll\":".len();
        let rest = &s.page[start..];
        let end = rest.find([',', '}']).unwrap();
        serde_json::from_str(&rest[..end]).unwrap()
    }

    #[test]
    fn reload_and_csv_alignment_keep_the_scroll_position_like_app_py() {
        let (_dir, p) = files(&["a.md"]);
        let mut s = state();
        s.open_tab(&p[0]);
        assert_eq!(page_scroll(&s), json!(0.0));
        assert_eq!(
            call(&mut s, "save_scroll", json!([0.25])).unwrap(),
            (json!(true), None)
        );
        call(&mut s, "refresh", json!([])).unwrap();
        assert_eq!(page_scroll(&s), json!(0.25));
        call(&mut s, "save_scroll", json!([0.5])).unwrap();
        call(&mut s, "toggle_csv_align", json!([])).unwrap();
        assert_eq!(page_scroll(&s), json!(0.5));
    }

    /// Writes `text` to `path` and gives it the modification time `time`.
    fn write_at(path: &Path, text: &str, time: std::time::SystemTime) {
        std::fs::write(path, text).unwrap();
        std::fs::OpenOptions::new()
            .write(true)
            .open(path)
            .unwrap()
            .set_modified(time)
            .unwrap();
    }

    #[test]
    fn documents_are_rendered_again_only_when_they_change_like_documents_py() {
        let (_dir, p) = files(&["a.md", "b.md"]);
        let t0 = std::fs::metadata(&p[0]).unwrap().modified().unwrap();
        let mut s = state();
        write_at(&p[0], "aaaa", t0);
        s.open_tab(&p[0]);
        assert!(s.page.contains("aaaa"));
        // Same time and length: a tab switch serves the cached page, not the file.
        write_at(&p[0], "bbbb", t0);
        s.open_tab(&p[1]);
        call(&mut s, "select_tab", json!([0])).unwrap();
        assert!(s.page.contains("aaaa"));
        // A new length reads again.
        write_at(&p[0], "ccccc", t0);
        call(&mut s, "select_tab", json!([1])).unwrap();
        call(&mut s, "select_tab", json!([0])).unwrap();
        assert!(s.page.contains("ccccc"));
        // So does a new time.
        let t1 = t0 + std::time::Duration::from_secs(5);
        write_at(&p[0], "ddddd", t1);
        call(&mut s, "select_tab", json!([1])).unwrap();
        call(&mut s, "select_tab", json!([0])).unwrap();
        assert!(s.page.contains("ddddd"));
        // Reload always reads from disk.
        write_at(&p[0], "eeeee", t1);
        call(&mut s, "select_tab", json!([1])).unwrap();
        call(&mut s, "select_tab", json!([0])).unwrap();
        assert!(s.page.contains("ddddd"));
        call(&mut s, "refresh", json!([])).unwrap();
        assert!(s.page.contains("eeeee"));
        // Bounded: one entry per (file, time, length, alignment), at most DOC_CACHE_LIMIT.
        assert_eq!(s.docs_cache.len(), 2);
        let names: Vec<String> = (0..DOC_CACHE_LIMIT + 5)
            .map(|i| format!("{i}.md"))
            .collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let (_more, many) = files(&names);
        for path in &many {
            s.open_tab(path);
        }
        assert_eq!(s.docs_cache.len(), DOC_CACHE_LIMIT);
    }

    #[test]
    fn changes_on_disk_reload_the_active_tab_and_mark_the_others_like_app_py() {
        let (_dir, p) = files(&["a.md", "b.md", "c.md"]);
        let t0 = std::fs::metadata(&p[0]).unwrap().modified().unwrap();
        let later = t0 + std::time::Duration::from_secs(5);
        let mut s = state();
        s.open_tab(&p[0]);
        s.open_tab(&p[1]);
        s.register(&p[2]);
        // Shown tabs are watched once each; one never shown is not.
        let watched: Vec<PathBuf> = s.watched().into_iter().map(|(p, _)| p).collect();
        assert_eq!(watched, [p[0].clone(), p[1].clone()]);
        assert!(poll(&s.watched(), FileState::inspect, || {}).is_empty());

        // The active tab: the page is asked to refresh through its own bridge, so its scroll
        // position is reported first; nothing is marked.
        write_at(&p[1], "# b2", later);
        let changed = poll(&s.watched(), FileState::inspect, || {});
        assert_eq!(changed.len(), 1);
        let (path, now) = changed[0].clone();
        let Some(UiEvent::Eval(script)) = s.file_changed(&path, now) else {
            panic!("the active tab reloads")
        };
        assert!(script.contains(&format!("dispatch(\"{}\", \"refresh\"", s.key)));
        assert!(s.stale.is_empty());
        call(&mut s, "refresh", json!([])).unwrap();
        assert!(s.page.contains("b2"));
        assert!(poll(&s.watched(), FileState::inspect, || {}).is_empty());

        // A background tab: marked stale and repainted with its dot, once.
        write_at(&p[0], "# a2", later);
        let (path, now) = poll(&s.watched(), FileState::inspect, || {})[0].clone();
        assert!(matches!(
            s.file_changed(&path, now),
            Some(UiEvent::Load { .. })
        ));
        assert!(s.page.contains(r#"data-stale="1" title"#));
        assert!(s.tab_infos()[0].stale && !s.tab_infos()[1].stale);
        let docs = serde_json::to_string(&s.sidebar().docs).unwrap();
        assert_eq!(docs.matches(r#""stale":true"#).count(), 1);
        assert_eq!(s.file_changed(&path, now), None);
        assert!(poll(&s.watched(), FileState::inspect, || {}).is_empty());
        // Selected, it shows the new text and loses its dot.
        call(&mut s, "select_tab", json!([0])).unwrap();
        assert!(s.page.contains("a2"));
        assert!(!s.page.contains(r#"data-stale="1" title"#));

        // A deleted file is no change; a closed tab is no longer watched.
        std::fs::remove_file(&p[1]).unwrap();
        assert!(poll(&s.watched(), FileState::inspect, || {}).is_empty());
        call(&mut s, "close_tab", json!([1])).unwrap();
        assert!(!s.shown_state.contains_key(&p[1]));
        assert_eq!(s.file_changed(&p[1], FileState::inspect(&p[0])), None);
    }

    #[test]
    fn each_tab_keeps_its_own_scroll_position() {
        let (_dir, p) = files(&["a.md", "b.md"]);
        let mut s = state();
        s.open_tab(&p[0]);
        call(&mut s, "save_scroll", json!([0.3])).unwrap();
        s.open_tab(&p[1]);
        assert_eq!(page_scroll(&s), json!(0.0));
        call(&mut s, "save_scroll", json!([0.7])).unwrap();
        call(&mut s, "select_tab", json!([0])).unwrap();
        assert_eq!(page_scroll(&s), json!(0.3));
        call(&mut s, "next_tab", json!([])).unwrap();
        assert_eq!(page_scroll(&s), json!(0.7));
        // Focusing an open document by opening it again keeps its position too.
        s.open_tab(&p[0]);
        assert_eq!(page_scroll(&s), json!(0.3));
        // Closing a tab drops its position with it.
        call(&mut s, "close_tab", json!([0])).unwrap();
        assert_eq!((s.current(), page_scroll(&s)), (Some(&p[1]), json!(0.7)));
    }

    #[test]
    fn links_back_and_forward_start_at_the_top_like_app_py() {
        let (_dir, p) = files(&["a.md", "b.md"]);
        let mut s = state();
        s.open_tab(&p[0]);
        call(&mut s, "save_scroll", json!([0.4])).unwrap();
        s.show(&p[1]);
        assert_eq!(page_scroll(&s), json!(0.0));
        call(&mut s, "save_scroll", json!([0.6])).unwrap();
        call(&mut s, "go_back", json!([])).unwrap();
        assert_eq!(page_scroll(&s), json!(0.0));
        call(&mut s, "save_scroll", json!([0.6])).unwrap();
        call(&mut s, "go_forward", json!([])).unwrap();
        assert_eq!(page_scroll(&s), json!(0.0));
        // Nothing to go to keeps the position, as app.py returns early.
        call(&mut s, "save_scroll", json!([0.6])).unwrap();
        call(&mut s, "go_forward", json!([])).unwrap();
        call(&mut s, "refresh", json!([])).unwrap();
        assert_eq!(page_scroll(&s), json!(0.6));
        // Following a link to the document already shown starts at the top too.
        s.show(&p[1]);
        assert_eq!(page_scroll(&s), json!(0.0));
    }

    /// The number of the page a call built.
    fn built(event: Option<UiEvent>) -> u64 {
        match event {
            Some(UiEvent::Load { page_no, .. }) => page_no,
            other => panic!("no page built: {other:?}"),
        }
    }

    /// The newest page loaded.
    fn loaded(s: &mut State) {
        s.load_succeeded(s.page_no);
    }

    /// A call from the page holding `key`, as the bridge makes it.
    fn call_as(s: State, key: &str, method: &str) -> (State, Result<Value, String>) {
        let shared = Mutex::new(s);
        let msg = IpcMessage {
            id: 1,
            key: key.to_string(),
            method: method.to_string(),
            args: Vec::new(),
        };
        let (result, _) = answer(&shared, &msg);
        (shared.into_inner().unwrap(), result)
    }

    #[test]
    fn a_failed_load_gives_the_calls_back_to_the_tab_on_screen() {
        let (_dir, p) = files(&["a.md", "b.md"]);
        let mut s = state();
        s.open_tab(&p[0]);
        s.open_tab(&p[1]);
        call(&mut s, "select_tab", json!([0])).unwrap();
        loaded(&mut s);
        let shown_key = s.key.clone();
        call(&mut s, "save_scroll", json!([0.3])).unwrap();
        // Switching to B fails to load: A stays on screen, with its key and its tab.
        let page = built(call(&mut s, "select_tab", json!([1])).unwrap().1);
        s.load_failed(page);
        assert_eq!(
            (s.key.as_str(), s.current()),
            (shown_key.as_str(), Some(&p[0]))
        );
        call(&mut s, "save_scroll", json!([0.9])).unwrap();
        assert_eq!((s.history[0].scroll, s.history[1].scroll), (0.9, 0.0));
        // The same switch, loaded: B's reports go to B.
        call(&mut s, "select_tab", json!([1])).unwrap();
        loaded(&mut s);
        call(&mut s, "save_scroll", json!([0.5])).unwrap();
        assert_eq!((s.history[0].scroll, s.history[1].scroll), (0.9, 0.5));
    }

    #[test]
    fn a_failed_load_keeps_the_tab_on_screen_when_two_tabs_show_one_document() {
        let (_dir, p) = files(&["a.md", "b.md", "c.md"]);
        let mut s = state();
        for path in &p {
            s.open_tab(path);
        }
        call(&mut s, "select_tab", json!([1])).unwrap();
        s.show(&p[0]);
        loaded(&mut s);
        assert_eq!((s.docs[..2].to_vec(), s.active), (vec![p[0].clone(); 2], 1));
        // Closing the inactive C fails to load: the second A is still on screen.
        let page = built(call(&mut s, "close_tab", json!([2])).unwrap().1);
        s.load_failed(page);
        assert_eq!(s.active, 1);
        call(&mut s, "save_scroll", json!([0.8])).unwrap();
        assert_eq!((s.history[0].scroll, s.history[1].scroll), (0.0, 0.8));
    }

    #[test]
    fn a_change_a_failed_load_never_showed_is_reported_again() {
        let (_dir, p) = files(&["a.md", "b.md"]);
        let t0 = std::fs::metadata(&p[0]).unwrap().modified().unwrap();
        let later = t0 + std::time::Duration::from_secs(5);
        let mut s = state();
        s.open_tab(&p[0]);
        s.open_tab(&p[1]);
        // A changes in the background and is marked; B changes while shown.
        write_at(&p[0], "# a2", later);
        let (path, now) = poll(&s.watched(), FileState::inspect, || {})[0].clone();
        s.file_changed(&path, now);
        loaded(&mut s);
        assert!(s.stale.contains(&p[0]));
        write_at(&p[1], "# b2", later);
        // Refreshing B, then switching to A, both fail to load: the old page is still there.
        for (name, args) in [("refresh", json!([])), ("select_tab", json!([0]))] {
            let page = built(call(&mut s, name, args).unwrap().1);
            s.load_failed(page);
        }
        // B's change is seen again, so the refresh is retried; A keeps its dot.
        let changed: Vec<PathBuf> = poll(&s.watched(), FileState::inspect, || {})
            .into_iter()
            .map(|(p, _)| p)
            .collect();
        assert_eq!(changed, [p[1].clone()]);
        assert!(s.stale.contains(&p[0]));
    }

    #[test]
    fn two_queued_pages_that_both_fail_leave_the_page_on_screen_working() {
        let (_dir, p) = files(&["b.md"]);
        let t0 = std::fs::metadata(&p[0]).unwrap().modified().unwrap();
        let mut s = state();
        s.open_tab(&p[0]);
        loaded(&mut s);
        let shown_key = s.key.clone();
        // The file changes, then two refreshes are built before either page loads: the
        // second one finds the first one's record and key.
        write_at(&p[0], "# b1", t0 + std::time::Duration::from_secs(5));
        let first = built(call(&mut s, "refresh", json!([])).unwrap().1);
        let second = built(call(&mut s, "refresh", json!([])).unwrap().1);
        s.load_failed(first);
        s.load_failed(second);
        // The first page is still on screen: the change is reported, so it is retried, and
        // that page's own calls still work.
        assert_eq!(poll(&s.watched(), FileState::inspect, || {}).len(), 1);
        let (mut s, result) = call_as(s, &shown_key, "refresh");
        assert!(result.is_ok(), "{result:?}");
        // A page that loads makes its record the shown one.
        loaded(&mut s);
        assert!(poll(&s.watched(), FileState::inspect, || {}).is_empty());
    }

    #[test]
    fn a_superseded_page_that_never_loaded_gives_the_screen_back() {
        let (_dir, p) = files(&["a.md"]);
        let mut s = state();
        s.open_tab(&p[0]);
        loaded(&mut s);
        let on_screen = s.key.clone();
        let two = built(Some(s.paint()));
        let three = built(Some(s.paint()));
        // Page 3 fails first; page 2 is still waiting, so its key is the one left.
        s.load_failed(three);
        assert_ne!(s.key, on_screen);
        // Page 2 is superseded and never loads: settled as a failure, the page on screen returns.
        s.load_failed(two);
        assert_eq!(s.key, on_screen);
    }

    #[test]
    fn a_change_shown_only_by_a_failed_page_survives_a_newer_page_loading() {
        let (_dir, p) = files(&["a.md", "b.md"]);
        let t0 = std::fs::metadata(&p[0]).unwrap().modified().unwrap();
        let mut s = state();
        s.open_tab(&p[0]);
        loaded(&mut s);
        // A changes and its refresh is built; then a hand-off opening B is built too.
        write_at(&p[0], "# a1", t0 + std::time::Duration::from_secs(5));
        let refresh = built(call(&mut s, "refresh", json!([])).unwrap().1);
        let open = built(Some(s.open_tabs(&[p[1].clone()])));
        // The refresh fails, the hand-off loads: B is on screen, A's change was never shown.
        s.load_failed(refresh);
        s.load_succeeded(open);
        assert_eq!(s.current(), Some(&p[1]));
        let (path, now) = poll(&s.watched(), FileState::inspect, || {})[0].clone();
        assert_eq!(path, p[0]);
        // Reported for the background tab: it gets its dot.
        built(s.file_changed(&path, now));
        assert!(s.stale.contains(&p[0]));
    }

    #[test]
    fn a_load_that_succeeds_after_a_failure_takes_over() {
        let (_dir, p) = files(&["a.md", "b.md"]);
        let mut s = state();
        s.open_tab(&p[0]);
        s.open_tab(&p[1]);
        loaded(&mut s);
        // Switching to A fails, then switching to A again loads.
        let failed = built(call(&mut s, "select_tab", json!([0])).unwrap().1);
        s.load_failed(failed);
        assert_eq!(s.current(), Some(&p[1]));
        let page = built(call(&mut s, "select_tab", json!([0])).unwrap().1);
        s.load_succeeded(page);
        let key = s.key.clone();
        // A later failure returns to that page, not to an earlier one.
        let failed = built(call(&mut s, "select_tab", json!([1])).unwrap().1);
        s.load_failed(failed);
        assert_eq!((s.key.as_str(), s.current()), (key.as_str(), Some(&p[0])));
        // A late result for a page already replaced changes nothing.
        s.load_failed(page);
        assert_eq!((s.key.as_str(), s.current()), (key.as_str(), Some(&p[0])));
    }

    #[test]
    fn only_the_lock_owner_takes_later_launches() {
        let dir = tempfile::tempdir().unwrap();
        let record = dir.path().join("instance.json");
        let mut owner = crate::instance::instance_lock(dir.path());
        let first = serve_hand_offs(dir.path(), &mut owner, |_| {}).unwrap();
        let written = std::fs::read_to_string(&record).unwrap();
        // A second window leaves the owner's record alone.
        assert!(serve_hand_offs(dir.path(), &mut None, |_| {}).is_none());
        assert_eq!(std::fs::read_to_string(&record).unwrap(), written);
        first.close();
        drop(owner);
        // A listener that cannot start releases the lock.
        let mut owner = crate::instance::instance_lock(dir.path());
        assert!(owner.is_some());
        assert!(serve_hand_offs(&dir.path().join("missing"), &mut owner, |_| {}).is_none());
        assert!(owner.is_none());
    }

    #[test]
    fn bad_scroll_values_are_refused_or_clamped() {
        let (_dir, p) = files(&["a.md"]);
        let mut s = state();
        // No document open: accepted, nothing to keep.
        assert!(call(&mut s, "save_scroll", json!([0.5])).is_ok());
        s.open_tab(&p[0]);
        call(&mut s, "save_scroll", json!([0.5])).unwrap();
        for bad in [
            json!([]),
            json!([null]),
            json!(["0.9"]),
            json!([[1]]),
            json!([{}]),
        ] {
            assert!(call(&mut s, "save_scroll", bad.clone()).is_err(), "{bad}");
        }
        call(&mut s, "refresh", json!([])).unwrap();
        assert_eq!(
            page_scroll(&s),
            json!(0.5),
            "a refused call changes nothing"
        );
        for (given, kept) in [
            (json!(-3), 0.0),
            (json!(7), 1.0),
            (json!(1e308), 1.0),
            (json!(-0.0), 0.0),
        ] {
            call(&mut s, "save_scroll", json!([given])).unwrap();
            call(&mut s, "refresh", json!([])).unwrap();
            assert_eq!(page_scroll(&s), json!(kept), "{given}");
        }
        // A non-finite number cannot come through JSON, but must not reach the page either.
        assert_eq!(clamp_scroll(f64::NAN), 0.0);
        assert_eq!(clamp_scroll(f64::INFINITY), 0.0);
    }

    #[test]
    fn every_page_gets_a_new_number_and_key() {
        let mut s = state();
        let first = s.paint();
        let (no, key) = (s.page_no, s.key.clone());
        let UiEvent::Load { url, title, .. } = first else {
            panic!("{first:?}")
        };
        assert_eq!(url, page_url(no, &key));
        assert_eq!(title, "md-view");
        assert!(s.page.contains(r#"<body class="mode-blank single-tab""#));
        s.paint();
        assert_eq!(s.page_no, no + 1);
        assert!(!key_matches(&key, &s.key), "the old page loses the bridge");
    }

    #[test]
    fn calls_from_a_stale_or_keyless_page_are_refused() {
        let st = Mutex::new(state());
        let msg = |key: &str, query: &str| IpcMessage {
            id: 1,
            key: key.to_string(),
            method: "set_find_query".into(),
            args: vec![json!(query)],
        };
        // Before the first page there is no key, so nothing passes, not even "".
        assert!(answer(&st, &msg("", "denied")).0.is_err());
        st.lock().unwrap().paint();
        let key = st.lock().unwrap().key.clone();
        for bad in ["", "wrong", "é"] {
            assert!(answer(&st, &msg(bad, "denied")).0.is_err(), "{bad}");
        }
        assert_eq!(st.lock().unwrap().find_query, "");
        assert_eq!(answer(&st, &msg(&key, "allowed")).0, Ok(json!(true)));
        assert_eq!(st.lock().unwrap().find_query, "allowed");
        st.lock().unwrap().paint();
        assert!(answer(&st, &msg(&key, "stale")).0.is_err());
        assert_eq!(st.lock().unwrap().find_query, "allowed");
        // A call made while a dialog is open on this thread is refused, not waited for.
        let fresh = st.lock().unwrap().key.clone();
        assert_eq!(
            modal(|| answer(&st, &msg(&fresh, "x")).0),
            Err("busy".into())
        );
        assert_eq!(st.lock().unwrap().find_query, "allowed");
        // A protocol worker holding the state for a moment delays a call; it does not refuse it.
        let held = st.lock().unwrap();
        std::thread::scope(|scope| {
            let call = scope.spawn(|| answer(&st, &msg(&fresh, "waited")).0);
            std::thread::sleep(std::time::Duration::from_millis(50));
            drop(held);
            assert_eq!(call.join().unwrap(), Ok(json!(true)));
        });
        assert_eq!(st.lock().unwrap().find_query, "waited");
    }

    #[test]
    fn closing_while_a_dialog_holds_the_state_is_ignored_not_deadlocked() {
        let dir = tempfile::tempdir().unwrap();
        let prefs = dir.path().join("prefs.json");
        let st = Arc::new(Mutex::new(State::new(Prefs::new(), Some(prefs.clone()))));
        // On its own thread: a regression deadlocks there, and the timeout fails the test.
        let (tx, rx) = std::sync::mpsc::channel();
        let shared = Arc::clone(&st);
        std::thread::spawn(move || {
            // As `answer` does: the guard is held while the dialog pumps the event loop.
            let _held = shared.lock().unwrap();
            let closed = modal(|| close_requested(&shared));
            let restored = modal(|| lock_unless_modal(&shared).is_some());
            let _ = tx.send((closed, restored));
        });
        let outcome = rx.recv_timeout(std::time::Duration::from_secs(5));
        assert_eq!(outcome, Ok((false, false)));
        assert!(!prefs.exists());
        // Without a dialog the close saves the view state and exits.
        assert!(close_requested(&st));
        assert!(prefs.exists());
    }

    #[test]
    fn opening_switches_or_inserts_tabs_like_app_py() {
        let (_dir, p) = files(&["a.md", "b.md", "c.md"]);
        let mut s = state();
        for path in &p[..2] {
            s.open_tab(path);
        }
        assert_eq!((s.docs.clone(), s.active), (p[..2].to_vec(), 1));
        s.active = 0;
        s.open_tab(&p[2]);
        assert_eq!(s.docs, [p[0].clone(), p[2].clone(), p[1].clone()]);
        assert_eq!(s.active, 1);
        s.open_tab(&p[0]);
        assert_eq!((s.docs.len(), s.active), (3, 0));
        assert!(s.title().starts_with("a.md - md-view [3]"));
        // The page shows the hierarchy, all three tabs and the active document.
        assert!(s
            .page
            .contains(r#"<div class="tab" role="tab" data-index="2""#));
        assert!(s.page.contains("\"docsTree\":[{"));
        assert!(s.page.contains("<h1"));
    }

    #[test]
    fn tab_selection_cycling_and_closing() {
        let (_dir, p) = files(&["a.md", "b.md", "c.md"]);
        let mut s = state();
        for path in &p {
            s.register(path);
        }
        assert!(call(&mut s, "select_tab", json!([2])).unwrap().1.is_some());
        assert_eq!(s.active, 2);
        assert!(call(&mut s, "select_tab", json!([2])).unwrap().1.is_none());
        assert!(call(&mut s, "select_tab", json!([9])).unwrap().1.is_none());
        assert!(call(&mut s, "select_tab", json!([-1])).unwrap().1.is_none());
        call(&mut s, "next_tab", json!([])).unwrap();
        assert_eq!(s.active, 0);
        call(&mut s, "prev_tab", json!([])).unwrap();
        assert_eq!(s.active, 2);
        // Closing before the active tab keeps the same document active.
        call(&mut s, "close_tab", json!([0])).unwrap();
        assert_eq!((s.docs.len(), s.current()), (2, Some(&p[2])));
        call(&mut s, "close_tab", json!([])).unwrap();
        assert_eq!((s.docs.clone(), s.active), (vec![p[1].clone()], 0));
        assert_eq!(
            call(&mut s, "close_tab", json!([-1])).unwrap().1,
            Some(UiEvent::Quit)
        );
        let mut empty = state();
        assert_eq!(
            call(&mut empty, "close_tab", json!([])).unwrap().1,
            Some(UiEvent::Quit)
        );
        assert!(call(&mut empty, "next_tab", json!([])).unwrap().1.is_none());
    }

    #[test]
    fn open_path_follows_links_resolved_through_the_base() {
        let (dir, p) = files(&["a.md", "b.md"]);
        std::fs::write(dir.path().join("setup.exe"), b"MZ").unwrap();
        let mut s = state();
        s.open_tab(&p[0]);
        let href = crate::security::file_url(&p[1]);
        let (opened, event) = call(&mut s, "open_path", json!([href])).unwrap();
        assert_eq!(opened, json!(true));
        assert!(event.is_some());
        // Replaces the active tab, as app.py's show does.
        assert_eq!(s.docs, [p[1].clone()]);
        // A program is only opened after asking; the test answers no.
        assert_eq!(
            call(&mut s, "open_path", json!(["setup.exe"])).unwrap(),
            (json!(false), None)
        );
        assert_eq!(
            call(&mut s, "open_path", json!(["#top"])).unwrap(),
            (json!(false), None)
        );
    }

    #[cfg(windows)]
    #[test]
    fn network_links_ask_before_any_access() {
        let mut s = state();
        s.ask = |q| {
            assert!(q.contains("another computer"), "{q}");
            false
        };
        for href in ["file://zeus/share/a.md", r"\\zeus\share\a.md"] {
            assert_eq!(
                call(&mut s, "open_path", json!([href])).unwrap(),
                (json!(false), None)
            );
        }
        let listing = call(&mut s, "list_dir", json!([r"\\zeus\share"]))
            .unwrap()
            .0;
        assert_eq!(listing["denied"], json!(true));
    }

    #[test]
    fn the_tree_opens_only_viewable_files_in_a_new_tab() {
        let (dir, p) = files(&["a.md", "b.md"]);
        std::fs::write(dir.path().join("setup.exe"), b"MZ").unwrap();
        let mut s = state();
        s.open_tab(&p[0]);
        let open = |s: &mut State, path: &Path| call(s, "open_from_tree", json!([path])).unwrap().0;
        assert_eq!(open(&mut s, &dir.path().join("setup.exe")), json!(false));
        assert_eq!(open(&mut s, dir.path()), json!(false));
        assert_eq!(open(&mut s, &dir.path().join("none.md")), json!(false));
        assert_eq!(open(&mut s, &p[1]), json!(true));
        assert_eq!((s.docs.len(), s.active), (2, 1));
    }

    #[test]
    fn list_dir_answers_in_trees_py_shape() {
        let (dir, _p) = files(&["a.md"]);
        let mut s = state();
        let path = dir.path().to_string_lossy().into_owned();
        let listing = call(&mut s, "list_dir", json!([path])).unwrap().0;
        assert_eq!(listing["denied"], json!(false));
        assert_eq!(listing["entries"][0]["name"], json!("a.md"));
        assert_eq!(listing["entries"][0]["dir"], json!(false));
        let missing = dir.path().join("missing").to_string_lossy().into_owned();
        let denied = call(&mut s, "list_dir", json!([missing])).unwrap().0;
        assert_eq!(
            (denied["denied"].clone(), denied["entries"].clone()),
            (json!(true), json!([]))
        );
    }

    #[test]
    fn setters_update_the_view_state() {
        let mut s = state();
        let sep = KEY_SEP;
        call(
            &mut s,
            "set_expanded",
            json!([[format!("home{sep}/x"), "no-root"]]),
        )
        .unwrap();
        assert_eq!(s.expanded, [format!("home{sep}/x")].into());
        call(
            &mut s,
            "set_sidebar",
            json!([false, 5000, {"docs": false, "evil": true}, 10]),
        )
        .unwrap();
        assert_eq!(
            (s.sidebar_visible, s.sidebar_width, s.docs_height),
            (false, 640, 60)
        );
        assert_eq!(Value::Object(s.panes.clone()), json!({"docs": false}));
        call(&mut s, "set_sidebar", json!([])).unwrap();
        assert!(s.sidebar_visible && s.sidebar_width == 640);
        assert_eq!(
            call(&mut s, "set_font", json!(["serif"])).unwrap().0,
            json!(true)
        );
        assert_eq!(
            call(&mut s, "set_font", json!(["comic"])).unwrap().0,
            json!(false)
        );
        assert_eq!(s.font, "serif");
        call(&mut s, "set_find_query", json!(["é".repeat(300)])).unwrap();
        assert_eq!(s.find_query.chars().count(), MAX_FIND_QUERY_CHARS);
        call(&mut s, "set_find_query", json!([null])).unwrap();
        assert_eq!(s.find_query, "");
        let saved = call(
            &mut s,
            "save_view_prefs",
            json!([{"zoom": 1e9, "style": "dark", "fit": false, "mode": "doc"}]),
        );
        assert_eq!(saved.unwrap().0, json!(true));
        assert_eq!((s.zoom, s.style.as_str(), s.fit), (5.0, "dark", false));
        call(&mut s, "save_view_prefs", json!([{"style": "neon"}])).unwrap();
        assert_eq!(s.style, "dark");
        assert_eq!(
            call(&mut s, "save_view_prefs", json!([{"zoom": "x"}]))
                .unwrap()
                .0,
            json!(false)
        );
        let (aligned, event) = call(&mut s, "toggle_csv_align", json!([])).unwrap();
        assert_eq!((aligned, event.is_some()), (json!(true), true));
        assert_eq!(s.prefs.get("csv_align"), Some(&json!(true)));
        assert_eq!(s.prefs.get("style_default"), Some(&json!(DEFAULT_STYLE)));
        assert_eq!(
            call(&mut s, "toggle_fullscreen", json!([])).unwrap().1,
            Some(UiEvent::ToggleFullscreen)
        );
    }

    #[test]
    fn prefs_are_written_through_config_and_read_back() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("prefs.json");
        let mut s = State::new(Prefs::new(), Some(path.clone()));
        call(
            &mut s,
            "set_sidebar",
            json!([false, 300, {"files": false}, 400]),
        )
        .unwrap();
        call(&mut s, "set_font", json!(["mono"])).unwrap();
        let back = State::new(load_prefs(&path), None);
        assert_eq!(
            (
                back.sidebar_visible,
                back.sidebar_width,
                back.docs_height,
                back.font.as_str()
            ),
            (false, 300, 400, "mono")
        );
        assert_eq!(Value::Object(back.panes), json!({"files": false}));
    }

    #[test]
    fn collapsed_folders_survive_a_repaint() {
        let (dir, p) = files(&["a.md"]);
        let sub = dir.path().join("sub");
        std::fs::create_dir(&sub).unwrap();
        std::fs::write(sub.join("b.md"), "# b").unwrap();
        let mut s = state();
        s.open_tab(&p[0]);
        s.open_tab(&sub.join("b.md"));
        let sub = canon(&sub);
        call(&mut s, "set_doc_collapsed", json!([[sub, ""]])).unwrap();
        assert_eq!(s.doc_collapsed, [sub.clone()].into());
        s.paint();
        let tree = build_doc_tree(&s.docs, s.active, &s.stale, &s.doc_collapsed);
        let folder = tree[0].children.iter().find(|c| c.is_dir).unwrap();
        assert!(!folder.open);
    }

    #[test]
    fn reveal_expands_every_folder_down_to_the_document() {
        let (dir, _p) = files(&[]);
        let root = canon(dir.path());
        let deep = root.join("x").join("y");
        std::fs::create_dir_all(&deep).unwrap();
        std::fs::write(deep.join("d.md"), "# d").unwrap();
        let mut s = state();
        s.roots = filesystem_roots(Some(&root), &[]);
        assert_eq!(
            call(&mut s, "reveal_active", json!([])).unwrap(),
            (json!(false), None)
        );
        s.open_tab(&deep.join("d.md"));
        assert!(call(&mut s, "reveal_active", json!([]))
            .unwrap()
            .1
            .is_some());
        for dir in [&root, &root.join("x"), &deep] {
            assert!(
                s.expanded
                    .contains(&node_key("anchor", &dir.to_string_lossy())),
                "{dir:?}"
            );
        }
        assert!(!s.expanded.contains(&node_key(
            "anchor",
            &root.parent().unwrap().to_string_lossy()
        )));
    }

    #[test]
    fn missing_folders_and_unreadable_documents_get_error_pages() {
        let (dir, _p) = files(&[]);
        let mut s = state();
        s.docs.push(dir.path().join("gone.md"));
        s.paint();
        assert!(s.page.contains("<h1>File not found</h1>"));
        s.docs[0] = dir.path().to_path_buf();
        s.paint();
        assert!(s.page.contains("<h1>That is a folder</h1>"));
    }

    #[test]
    fn the_protocol_serves_the_current_page_and_the_documents_folder_only() {
        let (dir, p) = files(&["a.md"]);
        let img = dir.path().join("img");
        std::fs::create_dir(&img).unwrap();
        std::fs::write(img.join("x.png"), b"PNG").unwrap();
        let st = Mutex::new(state());
        st.lock().unwrap().open_tab(&p[0]);
        let no = st.lock().unwrap().page_no;
        let page = serve(&st, &format!("/page/{no}"));
        assert_eq!(page.status(), 200);
        assert_eq!(page.headers()[header::CACHE_CONTROL], "no-store");
        assert!(String::from_utf8_lossy(page.body()).contains("<h1"));
        assert_eq!(serve(&st, &format!("/page/{}", no + 1)).status(), 404);
        let url = crate::security::file_url(&canon(&img.join("x.png")));
        let request = &url[crate::security::ORIGIN.len()..];
        let file = serve(&st, request);
        assert_eq!(
            (file.status().as_u16(), file.body().as_ref()),
            (200, b"PNG".as_ref())
        );
        assert_eq!(file.headers()[header::CONTENT_TYPE], "image/png");
        let outside = crate::security::file_url(&canon(dir.path()).parent().unwrap().join("x"));
        assert_eq!(
            serve(&st, &outside[crate::security::ORIGIN.len()..]).status(),
            403
        );
        assert_eq!(serve(&st, "/elsewhere").status(), 404);
        // With nothing open there is no folder to serve.
        assert_eq!(serve(&Mutex::new(state()), request).status(), 403);
    }

    #[test]
    fn the_protocol_serves_every_open_documents_folder_until_it_is_closed() {
        let dir = tempfile::tempdir().unwrap();
        let base = canon(dir.path());
        let (a, b) = (base.join("a"), base.join("b"));
        for d in [&a, &b, &base.join("c")] {
            std::fs::create_dir(d).unwrap();
            std::fs::write(d.join("x.png"), b"PNG").unwrap();
        }
        std::fs::write(a.join("a.md"), "# a").unwrap();
        std::fs::write(b.join("b.md"), "# b").unwrap();
        let st = Mutex::new(state());
        st.lock().unwrap().open_tab(&b.join("b.md"));
        st.lock().unwrap().open_tab(&a.join("a.md"));
        let status = |p: &Path| {
            let url = crate::security::file_url(p);
            serve(&st, &url[crate::security::ORIGIN.len()..]).status()
        };
        // The second tab is active; the first tab's folder is still served.
        assert_eq!(st.lock().unwrap().active, 1);
        assert_eq!(status(&b.join("x.png")), 200);
        assert_eq!(status(&a.join("x.png")), 200);
        // Not an open document's folder, nor traversal out of one.
        assert_eq!(status(&base.join("c").join("x.png")), 403);
        assert_eq!(status(&a.join("..").join("c").join("x.png")), 403);
        assert_eq!(status(&a.join("none.png")), 404);
        // Closed: its folder is refused again.
        st.lock().unwrap().close_tab(0);
        assert_eq!(status(&b.join("x.png")), 403);
        assert_eq!(status(&a.join("x.png")), 200);
    }

    #[test]
    fn start_up_zoom_comes_from_the_flag_then_prefs() {
        let prefs: Prefs = json!({"zoom": 1.5}).as_object().cloned().unwrap();
        assert_eq!(initial_zoom(None, &Prefs::new()), 1.0);
        assert_eq!(initial_zoom(None, &prefs), 1.5);
        assert_eq!(initial_zoom(Some(1.25), &prefs), 1.25);
        for bad in [f64::INFINITY, f64::NEG_INFINITY, f64::NAN, -2.0] {
            assert_eq!(initial_zoom(Some(bad), &Prefs::new()), 1.0, "{bad}");
        }
        assert_eq!(initial_zoom(Some(0.01), &prefs), 0.25);
        assert_eq!(initial_zoom(Some(99.0), &prefs), 5.0);
    }

    #[test]
    fn a_directory_argument_anchors_the_explorer_instead_of_opening() {
        let dir = tempfile::tempdir().unwrap();
        let (file, sub) = (dir.path().join("a.md"), dir.path().join("sub"));
        std::fs::write(&file, "# A").unwrap();
        std::fs::create_dir(&sub).unwrap();

        let mut s = state();
        let anchor = register_startup_paths(&mut s, &[file.clone(), sub.clone()]);
        assert_eq!(s.docs, [canon(&file)]);
        assert_eq!(anchor, Some(canon(&sub)));

        let mut s = state();
        let anchor = register_startup_paths(&mut s, std::slice::from_ref(&file));
        assert_eq!(anchor, Some(canon(dir.path())));

        // A missing relative document has an empty parent: no anchor, not "".
        let mut s = state();
        let anchor = register_startup_paths(&mut s, &[PathBuf::from("no-such-doc-xyz.md")]);
        assert_eq!(anchor, None);
    }

    #[test]
    fn register_adds_once_without_switching() {
        let dir = tempfile::tempdir().unwrap();
        let (a, b) = (dir.path().join("a.md"), dir.path().join("b.md"));
        let mut s = state();
        let got: Vec<usize> = [&a, &b, &a].iter().map(|p| s.register(p)).collect();
        assert_eq!(got, [0, 1, 0]);
        assert_eq!((s.docs.len(), s.active), (2, 0));
    }

    #[test]
    fn only_web_links_leave_for_the_browser() {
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
    fn protocol_queue_is_bounded_and_hands_back_what_it_cannot_take() {
        let (started, on_start) = std::sync::mpsc::channel::<u32>();
        let (release, on_release) = std::sync::mpsc::channel::<()>();
        let on_release = Arc::new(Mutex::new(on_release));
        let queue = spawn_workers("test", 1, 1, move |n: u32| {
            started.send(n).unwrap();
            on_release.lock().unwrap().recv().unwrap();
        })
        .unwrap();
        queue.try_send(1).unwrap();
        assert_eq!(on_start.recv().unwrap(), 1, "the worker is busy with 1");
        queue.try_send(2).unwrap();
        // Full: the job comes back, so its request can still be answered.
        assert!(matches!(queue.try_send(3), Err(TrySendError::Full(3))));
        release.send(()).unwrap();
        assert_eq!(on_start.recv().unwrap(), 2);
        release.send(()).unwrap();
    }

    #[test]
    fn rejected_settings_change_nothing() {
        let mut s = state();
        let before = (s.sidebar_visible, s.sidebar_width, s.docs_height);
        assert!(call(&mut s, "set_sidebar", json!([false, 300, [], 400])).is_err());
        assert_eq!((s.sidebar_visible, s.sidebar_width, s.docs_height), before);
        let before = (s.zoom, s.style.clone(), s.fit);
        let saved = call(
            &mut s,
            "save_view_prefs",
            json!([{"zoom": 2, "style": "dark", "fit": "bad"}]),
        );
        assert_eq!(saved.unwrap().0, json!(false));
        assert_eq!((s.zoom, s.style.clone(), s.fit), before);
        // A valid partial update still applies.
        call(&mut s, "save_view_prefs", json!([{"zoom": 2}])).unwrap();
        assert_eq!((s.zoom, s.style.clone(), s.fit), (2.0, before.1, before.2));
    }

    #[test]
    fn dialogs_do_not_hold_the_state_while_they_are_up() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::OnceLock;
        // `ask` and `pick` are plain functions: they reach the state through these statics.
        static SHARED: OnceLock<Mutex<State>> = OnceLock::new();
        static FREE: AtomicUsize = AtomicUsize::new(0);
        fn free() -> bool {
            // From another thread, as the watcher or the protocol would during the dialog.
            let shared = SHARED.get().unwrap();
            let got = std::thread::scope(|t| t.spawn(|| shared.try_lock().is_ok()).join());
            if got.unwrap() {
                FREE.fetch_add(1, Ordering::SeqCst);
            }
            false
        }
        let (_dir, p) = files(&["a.md"]);
        let mut s = state();
        s.open_tab(&p[0]);
        s.pick = |_| {
            free();
            Vec::new()
        };
        s.ask = |_| free();
        let shared = SHARED.get_or_init(|| Mutex::new(s));
        let key = shared.lock().unwrap().key.clone();
        let msg = |method: &str, args: Vec<Value>| IpcMessage {
            id: 1,
            key: key.clone(),
            method: method.into(),
            args,
        };
        assert_eq!(answer(shared, &msg("pick_file", vec![])).0, Ok(Value::Null));
        assert_eq!(answer(shared, &msg("new_tab", vec![])).0, Ok(Value::Null));
        // A file it cannot show is asked about; the answer is no.
        std::fs::write(p[0].with_file_name("x.exe"), b"MZ").unwrap();
        let link = msg("open_path", vec![json!("x.exe")]);
        assert_eq!(answer(shared, &link).0, Ok(json!(false)));
        assert_eq!(FREE.load(Ordering::SeqCst), 3);
        // A stale page still gets no dialog.
        assert!(answer(
            shared,
            &IpcMessage {
                key: "old".into(),
                ..link
            }
        )
        .0
        .is_err());
        assert_eq!(FREE.load(Ordering::SeqCst), 3);
    }

    #[test]
    fn a_load_older_than_the_page_shown_is_dropped() {
        let mut last = 1;
        let shown: Vec<bool> = [2, 4, 3, 4, 5].map(|n| newer_page(&mut last, n)).to_vec();
        assert_eq!(shown, [true, true, false, false, true]);
        assert_eq!(last, 5);
        // The window opens on no page (0): the first page built is taken.
        let UiEvent::Load { page_no, .. } = state().paint() else {
            panic!("no page")
        };
        assert!(newer_page(&mut 0, page_no));
        // Every paint numbers its page, so the event loop can tell the order.
        let mut s = state();
        let Some(UiEvent::Load { page_no, url, .. }) = Some(s.paint()) else {
            panic!("paint loads")
        };
        assert_eq!((page_no, url), (s.page_no, page_url(s.page_no, &s.key)));
    }

    #[test]
    fn picking_several_files_paints_once() {
        let mut s = state();
        // Missing files: each would still be read and rendered by a paint of its own.
        s.pick = |_| ["a.md", "b.md", "c.md"].map(PathBuf::from).to_vec();
        let before = s.page_no;
        let (first, event) = call(&mut s, "pick_file", json!([])).unwrap();
        assert!(first.is_string() && event.is_some());
        assert_eq!(s.page_no, before + 1, "one page for three files");
        assert_eq!((s.docs.len(), s.active), (3, 2));
    }

    #[test]
    fn background_follows_the_style() {
        assert_eq!(hex_rgba(style_bg("dark")), (0x0d, 0x11, 0x17, 255));
        assert_eq!(hex_rgba(style_bg("github")), (255, 255, 255, 255));
    }
}
