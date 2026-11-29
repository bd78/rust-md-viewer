//! Sidebar file tree and open-documents tree generation (port of trees.py - T4.5).

use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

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
pub fn list_directory_json(
    dir: &Path,
    expanded_paths: &HashSet<PathBuf>,
    max_depth: usize,
    current_depth: usize,
) -> Vec<TreeNode> {
    if current_depth >= max_depth {
        return Vec::new();
    }
    let mut entries = Vec::new();
    let Ok(read_dir) = fs::read_dir(dir) else {
        return entries;
    };

    for item in read_dir.flatten() {
        let path = item.path();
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
            Some(list_directory_json(
                &path,
                expanded_paths,
                max_depth,
                current_depth + 1,
            ))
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

    entries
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

        let nodes = list_directory_json(tmp.path(), &HashSet::new(), 10, 0);
        // .md and .txt should be included, .exe should be filtered out
        assert_eq!(nodes.len(), 2);
    }
}
