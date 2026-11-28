//! File modification checking and watcher state helper.

use std::fs;
use std::path::Path;
use std::time::SystemTime;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileState {
    pub modified: Option<SystemTime>,
    pub len: u64,
}

impl FileState {
    pub fn inspect(path: &Path) -> Self {
        let metadata = fs::metadata(path);
        let modified = metadata.as_ref().ok().and_then(|m| m.modified().ok());
        let len = metadata.as_ref().map(|m| m.len()).unwrap_or(0);
        Self { modified, len }
    }

    pub fn has_changed(&self, path: &Path) -> bool {
        let current = Self::inspect(path);
        self != &current
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_file_state_tracking() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("test.txt");
        fs::write(&path, b"hello").unwrap();

        let state = FileState::inspect(&path);
        assert!(!state.has_changed(&path));

        // Modify file
        std::thread::sleep(std::time::Duration::from_millis(10));
        fs::write(&path, b"hello world").unwrap();
        assert!(state.has_changed(&path));
    }
}
