//! Sidebar file tree and open-documents tree generation (port of trees.py - T4.5).

use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs;
use std::path::{Component, Path, PathBuf};

use crate::config::is_viewable_ext;
use crate::documents::suffix;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TreeNode {
    pub id: String,
    pub name: String,
    pub path: String,
    pub is_dir: bool,
    pub expanded: bool,
    pub children: Option<Vec<TreeNode>>,
}

/// Lists directory entries for the sidebar tree, filtering for viewable extensions and non-hidden items.
/// Fails when `dir` cannot be read, or reading it stops part-way (as py-md-view's `list(scandir)`);
/// an unreadable expanded sub-folder lists as empty.
pub fn list_directory_json(
    dir: &Path,
    expanded_paths: &HashSet<PathBuf>,
    max_depth: usize,
    current_depth: usize,
) -> std::io::Result<Vec<TreeNode>> {
    if current_depth >= max_depth {
        return Ok(Vec::new());
    }
    let mut entries = Vec::new();
    let read_dir = fs::read_dir(dir)?;

    for item in read_dir {
        // A failed entry means the listing is incomplete: fail rather than show part of it.
        let path = item?.path();
        let name = path
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();

        if name.starts_with('.') {
            continue;
        }

        #[cfg(windows)]
        {
            if let Ok(meta) = fs::metadata(&path) {
                use std::os::windows::fs::MetadataExt;
                let attrs = meta.file_attributes();
                // Skip hidden or system files/directories
                if (attrs & 0x2) != 0 || (attrs & 0x4) != 0 {
                    continue;
                }
            }
        }

        let is_dir = path.is_dir();
        if !is_dir && !is_viewable_ext(&suffix(&path)) {
            continue;
        }

        let expanded = expanded_paths.contains(&path);
        let children = if is_dir && expanded {
            Some(
                list_directory_json(&path, expanded_paths, max_depth, current_depth + 1)
                    .unwrap_or_default(),
            )
        } else {
            None
        };

        let id = path.to_string_lossy().into_owned();
        entries.push(TreeNode {
            id,
            name,
            path: path.to_string_lossy().into_owned(),
            is_dir,
            expanded,
            children,
        });
    }

    entries.sort_by(|a, b| match (a.is_dir, b.is_dir) {
        (true, false) => std::cmp::Ordering::Less,
        (false, true) => std::cmp::Ordering::Greater,
        _ => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
    });

    if entries.len() > 500 {
        entries.truncate(500);
    }

    Ok(entries)
}

fn root_node(name: String, path: &Path, expanded: bool) -> TreeNode {
    let p = path.to_string_lossy().into_owned();
    TreeNode {
        id: p.clone(),
        name,
        path: p,
        is_dir: true,
        expanded,
        children: None,
    }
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

/// Starting points for the explorer, as py-md-view's `filesystem_roots`: the folder of the
/// documents opened at launch (expanded), Home and its usual folders, then every drive.
/// Built from fixed places, not the working directory, so the tree is never empty.
pub fn filesystem_roots(anchor: Option<&Path>) -> Vec<TreeNode> {
    let mut roots: Vec<TreeNode> = Vec::new();
    let mut seen = HashSet::new();
    // `resolve` folds a symlinked or oddly spelled folder into the one it points at. Off for the
    // probed drive roots: canonicalizing an offline network drive can stall.
    let mut add = |name: String, path: PathBuf, expanded: bool, resolve: bool| {
        let key = if resolve {
            root_key(&dunce::canonicalize(&path).unwrap_or_else(|_| path.clone()))
        } else {
            root_key(&path)
        };
        if seen.insert(key) {
            roots.push(root_node(name, &path, expanded));
        }
    };
    if let Some(a) = anchor {
        let label = a.file_name().map_or_else(
            || a.display().to_string(),
            |n| n.to_string_lossy().into_owned(),
        );
        add(format!("{label} (documents)"), a.to_path_buf(), true, true);
    }
    let home = crate::config::home();
    if !home.as_os_str().is_empty() {
        add("Home".to_string(), home.clone(), false, true);
        for folder in ["Desktop", "Documents", "Downloads"] {
            let p = home.join(folder);
            if p.is_dir() {
                add(folder.to_string(), p, false, true);
            }
        }
    }
    if cfg!(windows) {
        // shortcut: probing each letter can stall on a disconnected network drive, as
        // py-md-view's fallback does; use GetLogicalDrives if that is ever hit.
        for letter in 'A'..='Z' {
            let p = PathBuf::from(format!("{letter}:\\"));
            if p.is_dir() {
                add(format!("{letter}:\\"), p, false, false);
            }
        }
    } else {
        add("/".to_string(), PathBuf::from("/"), false, false);
    }
    roots
}

/// A row of the open-documents tree: a folder, or an open document (`tab` = its index).
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct DocNode {
    pub name: String,
    pub path: String,
    pub is_dir: bool,
    pub tab: Option<usize>,
    pub active: bool,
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
            children: Vec::new(),
        }
    }
}

/// Most folder levels shown in the open-documents tree.
const MAX_DOC_TREE_DEPTH: usize = 64;

/// The open documents arranged by their folders, as py-md-view's `build_doc_tree`: one root per
/// drive (the deepest folder holding all its documents), only folders that hold a document, and
/// chains of single sub-folders folded into one row.
pub fn build_doc_tree(docs: &[PathBuf], active: usize) -> Vec<DocNode> {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_list_directory_json() {
        let tmp = tempfile::tempdir().unwrap();
        let md = tmp.path().join("test.md");
        let txt = tmp.path().join("test.txt");
        let exe = tmp.path().join("test.exe");
        std::fs::write(&md, b"# hello").unwrap();
        std::fs::write(&txt, b"text").unwrap();
        std::fs::write(&exe, b"binary").unwrap();

        let nodes = list_directory_json(tmp.path(), &HashSet::new(), 10, 0).unwrap();
        // .md and .txt should be included, .exe should be filtered out
        assert_eq!(nodes.len(), 2);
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
        let tree = build_doc_tree(&docs, 2);
        assert_eq!(tree.len(), 1);
        let root = &tree[0];
        assert_eq!(root.path, base.to_string_lossy());
        let names: Vec<_> = root.children.iter().map(|c| c.name.as_str()).collect();
        let sep = std::path::MAIN_SEPARATOR;
        assert_eq!(names, [format!("a{sep}b{sep}c").as_str(), "d", "z.md"]);
        let abc = &root.children[0];
        assert_eq!(abc.children.len(), 2);
        assert!(abc.children[1].active && abc.children[1].tab == Some(2));
        assert_eq!(root.children[2].tab, Some(0));
        assert!(build_doc_tree(&[], 0).is_empty());
    }

    #[test]
    fn list_fails_only_for_an_unreadable_top_folder() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("a.md"), b"# a").unwrap();
        assert!(list_directory_json(&tmp.path().join("missing"), &HashSet::new(), 1, 0).is_err());
        // Below the depth limit the file is listed; at the limit nothing is read.
        let below = list_directory_json(tmp.path(), &HashSet::new(), 1, 0).unwrap();
        assert_eq!(
            below.iter().map(|n| n.name.as_str()).collect::<Vec<_>>(),
            ["a.md"]
        );
        assert!(list_directory_json(tmp.path(), &HashSet::new(), 1, 1)
            .unwrap()
            .is_empty());
    }

    #[test]
    fn root_keys_fold_case_only_on_windows() {
        let same = root_key(Path::new("/h/documents")) == root_key(Path::new("/h/Documents"));
        assert_eq!(same, cfg!(windows));
    }

    #[test]
    fn very_deep_document_paths_are_capped() {
        let mut deep = PathBuf::from("/w");
        for _ in 0..10_000 {
            deep.push("d");
        }
        deep.push("leaf.md");
        let tree = build_doc_tree(&[PathBuf::from("/w/top.md"), deep], 1);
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
    fn roots_start_with_the_expanded_anchor_and_never_repeat() {
        let tmp = tempfile::tempdir().unwrap();
        let roots = filesystem_roots(Some(tmp.path()));
        assert!(roots[0].name.ends_with("(documents)"));
        assert!(roots[0].expanded);
        assert!(roots.len() > 1, "home or drives are always listed");
        let again = filesystem_roots(Some(&crate::config::home()));
        let homes = again.iter().filter(|r| r.path == again[0].path).count();
        assert_eq!(homes, 1);
        // Another spelling of Home (a symlink, say) is still one root; skipped when there is no Home.
        if let Ok(home) = dunce::canonicalize(crate::config::home()) {
            let spelled = filesystem_roots(Some(&home.join(".")));
            let same = |r: &TreeNode| dunce::canonicalize(&r.path).ok().as_ref() == Some(&home);
            assert_eq!(spelled.iter().filter(|r| same(r)).count(), 1);
        }
    }
}
