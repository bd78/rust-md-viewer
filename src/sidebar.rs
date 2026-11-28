//! Sidebar file tree representation and sorting.

use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SidebarEntry {
    pub path: PathBuf,
    pub name: String,
    pub is_dir: bool,
    pub children: Option<Vec<SidebarEntry>>,
}

/// Lists directory entries sorted with directories first, then files alphabetically.
pub fn list_directory(dir: &Path) -> Vec<SidebarEntry> {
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
            continue; // skip hidden files
        }
        let is_dir = path.is_dir();
        entries.push(SidebarEntry {
            path,
            name,
            is_dir,
            children: None,
        });
    }

    entries.sort_by(|a, b| match (a.is_dir, b.is_dir) {
        (true, false) => std::cmp::Ordering::Less,
        (false, true) => std::cmp::Ordering::Greater,
        _ => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
    });

    entries
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_list_directory_ordering() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("b.txt"), b"").unwrap();
        fs::write(dir.path().join("a.md"), b"").unwrap();
        fs::create_dir(dir.path().join("sub_dir")).unwrap();
        fs::write(dir.path().join(".hidden"), b"").unwrap();

        let entries = list_directory(dir.path());
        assert_eq!(entries.len(), 3);
        assert!(entries[0].is_dir); // sub_dir first
        assert_eq!(entries[0].name, "sub_dir");
        assert_eq!(entries[1].name, "a.md");
        assert_eq!(entries[2].name, "b.txt");
    }
}
