//! Sidebar file tree representation, recursive listing, sorting, and roots (Computer tree & Open docs).

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SidebarEntry {
    pub path: PathBuf,
    pub name: String,
    pub is_dir: bool,
    pub expanded: bool,
    pub children: Option<Vec<SidebarEntry>>,
}

/// Get filesystem roots (Home, Desktop, Documents, Downloads, and Windows logical drives or Unix root).
pub fn get_filesystem_roots() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    if let Some(home) = std::env::var_os("USERPROFILE")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(PathBuf::from))
    {
        roots.push(home.clone());
        for sub in ["Desktop", "Documents", "Downloads"] {
            let p = home.join(sub);
            if p.is_dir() {
                roots.push(p);
            }
        }
    }
    #[cfg(windows)]
    {
        for c in b'C'..=b'Z' {
            let drive = format!("{}:\\", c as char);
            let path = PathBuf::from(drive);
            if path.is_dir() {
                roots.push(path);
            }
        }
    }
    #[cfg(not(windows))]
    {
        roots.push(PathBuf::from("/"));
    }
    roots
}

pub fn list_directory(
    dir: &Path,
    expanded_paths: &HashSet<PathBuf>,
    max_depth: usize,
    current_depth: usize,
) -> Vec<SidebarEntry> {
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
        let is_dir = path.is_dir();
        let expanded = expanded_paths.contains(&path);
        let children = if is_dir && expanded {
            Some(list_directory(
                &path,
                expanded_paths,
                max_depth,
                current_depth + 1,
            ))
        } else {
            None
        };
        entries.push(SidebarEntry {
            path,
            name,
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

    entries
}
