//! The two sidebar trees (port of trees.py): directory listings, filesystem roots and the
//! open-documents tree. The nodes serialize to the JSON shapes trees.py builds, because the
//! viewer script (`assets/viewer.js`, unchanged from py-md-view) reads those keys.

use serde::Serialize;
use std::collections::HashSet;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::sync::mpsc::{channel, Receiver};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use crate::cache::Lru;
use crate::config::is_viewable_ext;
use crate::documents::suffix;

/// A directory listing this long is already unreadable.
pub const TREE_CHILD_LIMIT: usize = 500;
/// Deepest expanded folder rendered into the page; deeper ones load on demand.
pub const TREE_MAX_DEPTH: usize = 24;
/// Unit separator: cannot appear in a path or a root id.
pub const KEY_SEP: char = '\u{1f}';

/// A row of the computer tree, as trees.py's dicts.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct FsNode {
    pub name: String,
    pub path: String,
    pub dir: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub root: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub open: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub children: Option<Vec<FsNode>>,
    #[serde(skip_serializing_if = "is_zero")]
    pub more: usize,
}

fn is_zero(n: &usize) -> bool {
    *n == 0
}

impl FsNode {
    fn entry(name: String, path: &Path, dir: bool) -> Self {
        FsNode {
            name,
            path: path.to_string_lossy().into_owned(),
            dir,
            root: None,
            key: None,
            open: None,
            children: None,
            more: 0,
        }
    }
}

/// Identity of a row: the root it hangs from plus its path. One folder reachable from two
/// roots is two rows, each with its own open/closed state.
pub fn node_key(root_id: &str, path: &str) -> String {
    format!("{root_id}{KEY_SEP}{path}")
}

/// Dot-files and, on Windows, hidden or system entries.
fn is_hidden(entry: &fs::DirEntry, name: &str) -> bool {
    if name.starts_with('.') {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const HIDDEN_OR_SYSTEM: u32 = 0x2 | 0x4;
        if let Ok(meta) = entry.metadata() {
            return meta.file_attributes() & HIDDEN_OR_SYSTEM != 0;
        }
    }
    #[cfg(not(windows))]
    let _ = entry;
    false
}

/// Listings keyed by folder and its modification time (trees.py's `_DIR_CACHE`): every page
/// re-lists every expanded folder, and one whose time has not moved holds the same entries.
static DIR_CACHE: Mutex<Lru<(PathBuf, SystemTime), Listing>> = Mutex::new(Lru::new(128));

/// A folder's entries and how many more there were.
type Listing = (Vec<FsNode>, usize);

/// Sub-folders and viewable files of `dir` (folders first, each sorted by name ignoring case),
/// at most TREE_CHILD_LIMIT, plus how many more there were. Fails when `dir` cannot be read
/// or the listing stops part-way. Symlinks are not followed, as trees.py does.
pub fn dir_entries(dir: &Path) -> std::io::Result<(Vec<FsNode>, usize)> {
    let key = fs::metadata(dir)
        .and_then(|m| m.modified())
        .ok()
        .map(|t| (dir.to_path_buf(), t));
    if let Some(key) = &key {
        if let Some(hit) = DIR_CACHE.lock().ok().and_then(|mut c| c.get(key)) {
            return Ok(hit);
        }
    }
    // A failed listing is not kept: the folder may become readable.
    let listing = scan_dir(dir)?;
    if let (Some(key), Ok(mut cache)) = (key, DIR_CACHE.lock()) {
        cache.put(key, listing.clone());
    }
    Ok(listing)
}

fn scan_dir(dir: &Path) -> std::io::Result<(Vec<FsNode>, usize)> {
    let mut dirs = Vec::new();
    let mut files = Vec::new();
    for item in fs::read_dir(dir)? {
        let entry = item?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if is_hidden(&entry, &name) {
            continue;
        }
        let path = entry.path();
        if entry.file_type().is_ok_and(|t| t.is_dir()) {
            dirs.push(FsNode::entry(name, &path, true));
        } else if is_viewable_ext(&suffix(&path)) {
            files.push(FsNode::entry(name, &path, false));
        }
    }
    dirs.sort_by_cached_key(|n| n.name.to_lowercase());
    files.sort_by_cached_key(|n| n.name.to_lowercase());
    dirs.append(&mut files);
    let more = dirs.len().saturating_sub(TREE_CHILD_LIMIT);
    dirs.truncate(TREE_CHILD_LIMIT);
    Ok((dirs, more))
}

/// What makes two explorer roots the same folder: case only matters off Windows.
fn root_key(path: &Path) -> String {
    let key = path.to_string_lossy().into_owned();
    if cfg!(windows) {
        key.to_lowercase()
    } else {
        key
    }
}

/// The deepest folder holding every document (trees.py's `documents_anchor`, `commonpath` of
/// their folders), or the first one's folder when they share none (different drives). A
/// document without a folder (a missing relative path keeps its spelling) is left out.
pub fn documents_anchor(docs: &[PathBuf]) -> Option<PathBuf> {
    let parents: Vec<&Path> = docs
        .iter()
        .filter_map(|d| d.parent())
        .filter(|p| !p.as_os_str().is_empty())
        .collect();
    let first = *parents.first()?;
    let common = first
        .ancestors()
        .find(|a| parents.iter().all(|p| is_under(p, a)));
    Some(common.unwrap_or(first).to_path_buf())
}

/// Drive letters that exist, each probed on its own thread: trees.py asks GetLogicalDrives,
/// which needs `unsafe` here, and probing a disconnected network drive blocks for the SMB
/// timeout. Letters answering within `wait` are returned; slower ones arrive on the receiver.
pub fn probe_drives(
    probe: impl Fn(&Path) -> bool + Send + Sync + 'static,
    wait: Duration,
) -> (Vec<char>, Receiver<char>) {
    let (found, arrivals) = channel();
    let (done, finished) = channel::<()>();
    let probe = Arc::new(probe);
    let mut started = 0;
    for letter in 'A'..='Z' {
        let (probe, found, done) = (Arc::clone(&probe), found.clone(), done.clone());
        let spawned = std::thread::Builder::new()
            .name(format!("mdview-drive-{letter}"))
            .spawn(move || {
                if probe(&PathBuf::from(format!("{letter}:\\"))) {
                    let _ = found.send(letter);
                }
                let _ = done.send(());
            });
        // A thread the OS refuses only loses that letter.
        started += usize::from(spawned.is_ok());
    }
    let begun = Instant::now();
    for _ in 0..started {
        let left = wait.saturating_sub(begun.elapsed());
        if finished.recv_timeout(left).is_err() {
            break;
        }
    }
    let mut drives: Vec<char> = arrivals.try_iter().collect();
    drives.sort_unstable();
    (drives, arrivals)
}

/// Starting points for the computer tree, as trees.py's `filesystem_roots`: the folder of the
/// documents opened at launch, Home and its usual folders, then `drives` (Windows) or `/`.
/// Built from fixed places, not the working directory, so the tree is never empty. The caller
/// builds it once per session: the anchor must not follow the documents around.
pub fn filesystem_roots(anchor: Option<&Path>, drives: &[char]) -> Vec<FsNode> {
    let mut roots: Vec<FsNode> = Vec::new();
    let mut seen = HashSet::new();
    // `resolve` folds a symlinked or oddly spelled folder into the one it points at. Off for the
    // probed drive roots: canonicalizing an offline network drive can stall.
    let mut add = |id: &str, name: String, path: PathBuf, resolve: bool| {
        let key = if resolve {
            root_key(&dunce::canonicalize(&path).unwrap_or_else(|_| path.clone()))
        } else {
            root_key(&path)
        };
        if seen.insert(key) {
            let mut node = FsNode::entry(name, &path, true);
            node.key = Some(node_key(id, &node.path));
            node.root = Some(id.to_string());
            roots.push(node);
        }
    };
    if let Some(a) = anchor {
        let label = a.file_name().map_or_else(
            || a.display().to_string(),
            |n| n.to_string_lossy().into_owned(),
        );
        add(
            "anchor",
            format!("{label} (documents)"),
            a.to_path_buf(),
            true,
        );
    }
    let home = crate::config::home();
    if !home.as_os_str().is_empty() {
        add("home", "Home".to_string(), home.clone(), true);
        for folder in ["Desktop", "Documents", "Downloads"] {
            let p = home.join(folder);
            if p.is_dir() {
                add(&folder.to_lowercase(), folder.to_string(), p, true);
            }
        }
    }
    if cfg!(windows) {
        for letter in drives {
            let p = PathBuf::from(format!("{letter}:\\"));
            let id = format!("drive-{}", letter.to_ascii_lowercase());
            add(&id, format!("{letter}:\\"), p, false);
        }
    } else {
        add("root", "/".to_string(), PathBuf::from("/"), false);
    }
    roots
}

/// The roots plus the children of every expanded folder (`expanded` holds node keys), as
/// trees.py's `build_fs_tree`: the open branches are complete the moment the page appears.
pub fn build_fs_tree(roots: &[FsNode], expanded: &HashSet<String>) -> Vec<FsNode> {
    roots
        .iter()
        .map(|root| {
            let id = root.root.clone().unwrap_or_default();
            fs_node(root.clone(), &id, 0, expanded)
        })
        .collect()
}

fn fs_node(mut node: FsNode, root_id: &str, depth: usize, expanded: &HashSet<String>) -> FsNode {
    let key = node
        .key
        .take()
        .unwrap_or_else(|| node_key(root_id, &node.path));
    node.root = Some(root_id.to_string());
    if node.dir {
        let open = expanded.contains(&key);
        node.open = Some(open);
        if open && depth < TREE_MAX_DEPTH {
            // An unreadable folder shows as empty, as trees.py does.
            let (children, more) = dir_entries(Path::new(&node.path)).unwrap_or_default();
            node.children = Some(
                children
                    .into_iter()
                    .map(|c| fs_node(c, root_id, depth + 1, expanded))
                    .collect(),
            );
            node.more = more;
        }
    }
    node.key = Some(key);
    node
}

/// Windows paths compare ignoring case and trailing separators; POSIX ones only the latter.
pub fn same_path(a: &Path, b: &Path) -> bool {
    let norm = |p: &Path| {
        let s = p.to_string_lossy();
        let s = if cfg!(windows) {
            s.trim_end_matches(['\\', '/'])
        } else {
            s.trim_end_matches('/')
        };
        if cfg!(windows) {
            s.to_lowercase()
        } else {
            s.to_string()
        }
    };
    norm(a) == norm(b)
}

/// Whether `child` is `parent` or sits inside it.
pub fn is_under(child: &Path, parent: &Path) -> bool {
    child.ancestors().any(|p| same_path(p, parent))
}

/// A row of the open-documents tree: a folder, or an open document (`tab` = its index).
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct DocNode {
    pub name: String,
    pub path: String,
    #[serde(rename = "dir")]
    pub is_dir: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tab: Option<usize>,
    pub active: bool,
    pub open: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub is_root: bool,
    /// Changed on disk since its tab was last shown: the row shows a dot.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub stale: bool,
    pub children: Vec<DocNode>,
}

impl DocNode {
    fn dir(name: String, path: &Path) -> Self {
        DocNode {
            name,
            path: path.to_string_lossy().into_owned(),
            is_dir: true,
            tab: None,
            active: false,
            open: true,
            is_root: false,
            stale: false,
            children: Vec::new(),
        }
    }
}

/// Most folder levels shown in the open-documents tree.
const MAX_DOC_TREE_DEPTH: usize = 64;

/// The open documents arranged by their folders, as trees.py's `build_doc_tree`: one root per
/// drive (the deepest folder holding all its documents), only folders that hold a document, and
/// chains of single sub-folders folded into one row. Documents in `stale` changed on disk since
/// they were shown. Folders in `collapsed` start closed: the page is rebuilt on every
/// navigation, so that state is applied here.
pub fn build_doc_tree(
    docs: &[PathBuf],
    active: usize,
    stale: &HashSet<PathBuf>,
    collapsed: &HashSet<PathBuf>,
) -> Vec<DocNode> {
    // Grouped by drive (or "/"): documents on different drives share no folder.
    let mut groups: Vec<(std::ffi::OsString, Vec<(usize, &Path)>)> = Vec::new();
    for (i, path) in docs.iter().enumerate() {
        let key = path
            .components()
            .next()
            .map(|c| c.as_os_str().to_ascii_lowercase())
            .unwrap_or_default();
        match groups.iter_mut().find(|(k, _)| *k == key) {
            Some((_, items)) => items.push((i, path)),
            None => groups.push((key, vec![(i, path)])),
        }
    }
    groups.sort_by(|a, b| a.0.cmp(&b.0));

    let mut roots = Vec::new();
    for (_, items) in groups {
        let mut base = items
            .first()
            .and_then(|(_, p)| p.parent())
            .unwrap_or(Path::new(""));
        while !items.iter().all(|(_, p)| p.starts_with(base)) {
            match base.parent() {
                Some(up) => base = up,
                None => break,
            }
        }
        let mut root = DocNode::dir(base.display().to_string(), base);
        root.is_root = true;
        for (index, path) in items {
            let rel: Vec<_> = path
                .strip_prefix(base)
                .map(|r| r.components().collect())
                .unwrap_or_default();
            let name = path.file_name().map_or_else(
                || path.display().to_string(),
                |n| n.to_string_lossy().into_owned(),
            );
            let leaf = DocNode {
                name,
                path: path.to_string_lossy().into_owned(),
                is_dir: false,
                tab: Some(index),
                active: index == active,
                open: false,
                is_root: false,
                stale: stale.contains(path),
                children: Vec::new(),
            };
            // Capped, so the recursive insert, sort and fold stay shallow; deeper documents sit
            // in the deepest folder kept.
            let depth = rel.len().saturating_sub(1).min(MAX_DOC_TREE_DEPTH);
            let folders = rel.get(..depth).unwrap_or_default();
            insert_doc(&mut root, base.to_path_buf(), folders, leaf);
        }
        sort_doc_tree(&mut root);
        for child in &mut root.children {
            compact_doc_tree(child);
        }
        // After compaction, so the flag keys on the row's final path.
        apply_collapsed(&mut root, collapsed);
        roots.push(root);
    }
    roots
}

/// Puts `leaf` under `node`, creating the `folders` on the way down.
fn insert_doc(node: &mut DocNode, mut at: PathBuf, folders: &[Component], leaf: DocNode) {
    let Some((part, rest)) = folders.split_first() else {
        node.children.push(leaf);
        return;
    };
    let name = part.as_os_str().to_string_lossy().into_owned();
    at.push(part);
    let i = match node
        .children
        .iter()
        .position(|c| c.is_dir && c.name == name)
    {
        Some(i) => i,
        None => {
            node.children.push(DocNode::dir(name, &at));
            node.children.len() - 1
        }
    };
    if let Some(child) = node.children.get_mut(i) {
        insert_doc(child, at, rest, leaf);
    }
}

fn sort_doc_tree(node: &mut DocNode) {
    node.children
        .sort_by_key(|c| (!c.is_dir, c.name.to_lowercase()));
    for child in &mut node.children {
        sort_doc_tree(child);
    }
}

/// Folds a folder whose only child is a folder into one row ("a/b"). Roots are never folded.
fn compact_doc_tree(node: &mut DocNode) {
    for child in &mut node.children {
        compact_doc_tree(child);
    }
    while node.children.len() == 1 && node.children.first().is_some_and(|c| c.is_dir) {
        let only = node.children.remove(0);
        node.name = format!("{}{}{}", node.name, std::path::MAIN_SEPARATOR, only.name);
        node.path = only.path;
        node.children = only.children;
    }
}

fn apply_collapsed(node: &mut DocNode, collapsed: &HashSet<PathBuf>) {
    if node.is_dir {
        node.open = !collapsed.contains(Path::new(&node.path));
    }
    for child in &mut node.children {
        apply_collapsed(child, collapsed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn dir_entries_lists_folders_first_and_only_viewable_files() {
        let tmp = tempfile::tempdir().unwrap();
        for f in ["b.md", "A.txt", "test.exe", ".hidden.md"] {
            std::fs::write(tmp.path().join(f), b"x").unwrap();
        }
        std::fs::create_dir(tmp.path().join("zdir")).unwrap();
        let (nodes, more) = dir_entries(tmp.path()).unwrap();
        let names: Vec<_> = nodes.iter().map(|n| n.name.as_str()).collect();
        assert_eq!(names, ["zdir", "A.txt", "b.md"]);
        assert_eq!(more, 0);
        // The shape the viewer script reads: {name, path, dir}.
        let json = serde_json::to_value(&nodes[0]).unwrap();
        assert_eq!(
            json,
            json!({"name": "zdir", "path": tmp.path().join("zdir").to_string_lossy(), "dir": true})
        );
        assert!(dir_entries(&tmp.path().join("missing")).is_err());
    }

    /// Sets a folder's modification time.
    fn touch_dir(dir: &Path, time: SystemTime) {
        let mut open = fs::OpenOptions::new();
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            // FILE_FLAG_BACKUP_SEMANTICS: needed to open a folder.
            open.write(true).custom_flags(0x0200_0000);
        }
        #[cfg(not(windows))]
        open.read(true);
        open.open(dir).unwrap().set_modified(time).unwrap();
    }

    #[test]
    fn dir_entries_are_cached_until_the_folder_changes() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        std::fs::write(dir.join("a.md"), b"x").unwrap();
        let names = || -> Vec<String> {
            dir_entries(dir)
                .unwrap()
                .0
                .into_iter()
                .map(|n| n.name)
                .collect()
        };
        let then = fs::metadata(dir).unwrap().modified().unwrap();
        assert_eq!(names(), ["a.md"]);
        // Same folder time: served from the cache, without the new file.
        std::fs::write(dir.join("b.md"), b"x").unwrap();
        touch_dir(dir, then);
        assert_eq!(names(), ["a.md"]);
        // A new time lists again.
        touch_dir(dir, then + std::time::Duration::from_secs(5));
        assert_eq!(names(), ["a.md", "b.md"]);
    }

    #[test]
    fn dir_entries_caps_long_listings() {
        let tmp = tempfile::tempdir().unwrap();
        for i in 0..TREE_CHILD_LIMIT + 3 {
            std::fs::write(tmp.path().join(format!("{i:04}.md")), b"").unwrap();
        }
        let (nodes, more) = dir_entries(tmp.path()).unwrap();
        assert_eq!((nodes.len(), more), (TREE_CHILD_LIMIT, 3));
    }

    #[test]
    fn fs_tree_expands_only_keyed_folders() {
        let tmp = tempfile::tempdir().unwrap();
        let sub = tmp.path().join("sub");
        std::fs::create_dir(&sub).unwrap();
        std::fs::write(sub.join("a.md"), b"x").unwrap();
        let roots = filesystem_roots(Some(tmp.path()), &[]);
        let anchor = &roots[0];
        assert_eq!(anchor.root.as_deref(), Some("anchor"));
        let mut expanded = HashSet::new();
        expanded.insert(anchor.key.clone().unwrap());
        let sub_text = sub.to_string_lossy().into_owned();
        expanded.insert(node_key("anchor", &sub_text));
        // The same folder under another root is a different row: not expanded by this key.
        expanded.insert(node_key("home", "unrelated"));
        let tree = build_fs_tree(&roots[..1], &expanded);
        let top = &tree[0];
        assert_eq!(top.open, Some(true));
        let kids = top.children.as_ref().unwrap();
        assert_eq!(
            kids[0].key.as_deref(),
            Some(node_key("anchor", &sub_text).as_str())
        );
        assert_eq!(kids[0].children.as_ref().unwrap()[0].name, "a.md");
        let closed = build_fs_tree(&roots[..1], &HashSet::new());
        assert_eq!(
            (closed[0].open, closed[0].children.is_none()),
            (Some(false), true)
        );
    }

    #[test]
    fn doc_tree_groups_by_folder_and_folds_single_chains() {
        let base = PathBuf::from("/w");
        let docs = vec![
            base.join("z.md"),
            base.join("a").join("b").join("c").join("one.md"),
            base.join("a").join("b").join("c").join("two.md"),
            base.join("d").join("three.md"),
        ];
        let tree = build_doc_tree(&docs, 2, &HashSet::new(), &HashSet::new());
        assert_eq!(tree.len(), 1);
        let root = &tree[0];
        assert!(root.is_root && root.open);
        assert_eq!(root.path, base.to_string_lossy());
        let names: Vec<_> = root.children.iter().map(|c| c.name.as_str()).collect();
        let sep = std::path::MAIN_SEPARATOR;
        assert_eq!(names, [format!("a{sep}b{sep}c").as_str(), "d", "z.md"]);
        let abc = &root.children[0];
        assert_eq!(abc.children.len(), 2);
        assert!(abc.children[1].active && abc.children[1].tab == Some(2));
        assert_eq!(root.children[2].tab, Some(0));
        assert!(build_doc_tree(&[], 0, &HashSet::new(), &HashSet::new()).is_empty());
    }

    #[test]
    fn doc_tree_serializes_as_trees_py_and_keeps_collapsed_folders() {
        let docs = vec![PathBuf::from("/w/d/x.md"), PathBuf::from("/w/y.md")];
        let d = PathBuf::from("/w").join("d");
        let collapsed: HashSet<PathBuf> = [d.clone()].into();
        let tree = build_doc_tree(&docs, 1, &HashSet::new(), &collapsed);
        let json = serde_json::to_value(&tree).unwrap();
        let root = &json[0];
        assert_eq!(
            [&root["dir"], &root["is_root"], &root["open"]],
            [&json!(true); 3]
        );
        let folder = &root["children"][0];
        assert_eq!(folder["path"], json!(d.to_string_lossy()));
        assert_eq!(folder["open"], json!(false));
        assert!(folder.get("is_root").is_none() && folder.get("tab").is_none());
        let leaf = &root["children"][1];
        assert_eq!(
            (
                leaf["tab"].clone(),
                leaf["active"].clone(),
                leaf["dir"].clone()
            ),
            (json!(1), json!(true), json!(false))
        );
    }

    #[test]
    fn root_keys_fold_case_only_on_windows() {
        let same = root_key(Path::new("/h/documents")) == root_key(Path::new("/h/Documents"));
        assert_eq!(same, cfg!(windows));
        assert_eq!(
            same_path(Path::new("/h/Docs/"), Path::new("/h/docs")),
            cfg!(windows)
        );
        assert!(is_under(Path::new("/h/a/b.md"), Path::new("/h/a")));
        assert!(!is_under(Path::new("/h/ab/b.md"), Path::new("/h/a")));
    }

    #[test]
    fn very_deep_document_paths_are_capped() {
        let mut deep = PathBuf::from("/w");
        for _ in 0..10_000 {
            deep.push("d");
        }
        deep.push("leaf.md");
        let tree = build_doc_tree(
            &[PathBuf::from("/w/top.md"), deep],
            1,
            &HashSet::new(),
            &HashSet::new(),
        );
        let mut node = &tree[0];
        let mut levels = 0;
        while let Some(dir) = node.children.iter().find(|c| c.is_dir) {
            node = dir;
            levels += 1;
        }
        let leaf = node.children.iter().find(|c| !c.is_dir).unwrap();
        assert_eq!(
            (leaf.name.as_str(), leaf.tab, leaf.active),
            ("leaf.md", Some(1), true)
        );
        assert!(levels <= MAX_DOC_TREE_DEPTH);
    }

    #[test]
    fn roots_start_with_the_anchor_and_never_repeat() {
        let tmp = tempfile::tempdir().unwrap();
        let roots = filesystem_roots(Some(tmp.path()), &[]);
        assert!(roots[0].name.ends_with("(documents)"));
        assert_eq!(roots[0].root.as_deref(), Some("anchor"));
        let key = roots[0].key.as_deref().unwrap();
        assert_eq!(key, node_key("anchor", &roots[0].path));
        assert!(roots.len() > 1, "home or drives are always listed");
        let again = filesystem_roots(Some(&crate::config::home()), &[]);
        let homes = again.iter().filter(|r| r.path == again[0].path).count();
        assert_eq!(homes, 1);
        // Another spelling of Home (a symlink, say) is still one root; skipped when there is no Home.
        if let Ok(home) = dunce::canonicalize(crate::config::home()) {
            let spelled = filesystem_roots(Some(&home.join(".")), &[]);
            let same = |r: &FsNode| dunce::canonicalize(&r.path).ok().as_ref() == Some(&home);
            assert_eq!(spelled.iter().filter(|r| same(r)).count(), 1);
        }
    }

    #[test]
    fn the_anchor_is_the_common_folder_of_the_documents_like_trees_py() {
        let p = |s: &str| PathBuf::from(s.replace('/', std::path::MAIN_SEPARATOR_STR));
        let docs = |list: &[&str]| list.iter().map(|s| p(s)).collect::<Vec<_>>();
        for (given, anchor) in [
            (&[][..], None),
            (&["/w/a/x.md"][..], Some("/w/a")),
            (&["/w/a/x.md", "/w/b/y.md"], Some("/w")),
            (&["/w/a/x.md", "/w/a/b/y.md"], Some("/w/a")),
            // By whole folder names, not by text: /w/ab is not inside /w/a.
            (&["/w/ab/x.md", "/w/a/y.md"], Some("/w")),
            (&["/x.md", "/w/y.md"], Some("/")),
            // A document without a folder is left out.
            (&["x.md", "/w/y.md"], Some("/w")),
            (&["x.md"], None),
        ] {
            assert_eq!(documents_anchor(&docs(given)), anchor.map(p), "{given:?}");
        }
        if cfg!(windows) {
            // Different drives share no folder: the first document's folder, as trees.py.
            let split = docs(&[r"C:\a\x.md", r"D:\b\y.md"]);
            assert_eq!(documents_anchor(&split), Some(p(r"C:\a")));
            // Case does not matter on Windows; the first spelling is kept.
            let cased = docs(&[r"C:\A\x.md", r"c:\a\b\y.md"]);
            assert_eq!(documents_anchor(&cased), Some(p(r"C:\A")));
        }
    }

    /// Every letter `late` still delivers, until the last probe thread has finished and the
    /// channel closes (a join). The timeout only stops a hung test; it decides nothing.
    fn drain(late: &Receiver<char>) -> Vec<char> {
        let mut letters = Vec::new();
        loop {
            match late.recv_timeout(Duration::from_secs(60)) {
                Ok(letter) => letters.push(letter),
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return letters,
                Err(e) => panic!("probe threads still running: {e}"),
            }
        }
    }

    #[test]
    fn drives_are_probed_off_the_calling_thread_and_answered_once() {
        let caller = std::thread::current().id();
        let probe = move |p: &Path| {
            assert_ne!(std::thread::current().id(), caller, "probed on the caller");
            p.to_string_lossy() == "C:\\"
        };
        // No probe blocks, so an unbounded wait returns once every thread has answered.
        let (seen, late) = probe_drives(probe, Duration::MAX);
        assert_eq!(seen, ['C']);
        assert!(drain(&late).is_empty());
    }

    #[test]
    fn slow_drives_arrive_later_each_once() {
        // Two disconnected network drives: they answer only when the test lets them.
        let (unblock, blocked) = std::sync::mpsc::channel::<()>();
        let blocked = Mutex::new(blocked);
        let probe = move |p: &Path| match p.to_string_lossy().as_ref() {
            "C:\\" | "Q:\\" => blocked.lock().is_ok_and(|rx| rx.recv().is_ok()),
            _ => false,
        };
        // Returning at all proves the call did not wait for them: they are still blocked.
        let (seen, late) = probe_drives(probe, Duration::ZERO);
        assert!(seen.is_empty(), "{seen:?}");
        unblock.send(()).unwrap();
        unblock.send(()).unwrap();
        let mut arrived = drain(&late);
        arrived.sort_unstable();
        assert_eq!(arrived, ['C', 'Q']);
    }

    #[test]
    fn a_maximal_wait_does_not_overflow_the_deadline() {
        let (drives, _late) = probe_drives(|_| false, Duration::MAX);
        assert!(drives.is_empty());
    }

    #[cfg(windows)]
    #[test]
    fn drives_are_listed_without_touching_them() {
        // Q: is never probed here: it comes from the list, as trees.py's GetLogicalDrives.
        let roots = filesystem_roots(None, &['Q']);
        let q: Vec<_> = roots.iter().filter(|r| r.path == "Q:\\").collect();
        assert_eq!(q.len(), 1);
        assert_eq!(q[0].root.as_deref(), Some("drive-q"));
        // A local drive that is both the anchor (spelled in lower case) and in the list is one
        // root. Counted by `root_key`, so a duplicate spelled differently is still caught.
        let local = std::env::temp_dir()
            .to_string_lossy()
            .chars()
            .next()
            .unwrap_or('C')
            .to_ascii_uppercase();
        let anchor = PathBuf::from(format!("{}:\\", local.to_ascii_lowercase()));
        let roots = filesystem_roots(Some(&anchor), &[local]);
        let key = root_key(Path::new(&format!("{local}:\\")));
        let same = roots.iter().filter(|r| root_key(Path::new(&r.path)) == key);
        assert_eq!(same.count(), 1, "{roots:?}");
    }
}
