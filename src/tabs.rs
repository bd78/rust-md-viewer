//! Tab management and navigation history (back/forward).

use std::path::PathBuf;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tab {
    pub path: PathBuf,
    pub title: String,
}

#[derive(Debug, Clone)]
pub struct TabManager {
    tabs: Vec<Tab>,
    active_index: usize,
    history: Vec<PathBuf>,
    history_pos: usize,
}

impl TabManager {
    pub fn new(initial_path: PathBuf) -> Self {
        let title = initial_path
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Untitled".to_string());
        let tab = Tab {
            path: initial_path.clone(),
            title,
        };
        Self {
            tabs: vec![tab],
            active_index: 0,
            history: vec![initial_path],
            history_pos: 0,
        }
    }

    pub fn tabs(&self) -> &[Tab] {
        &self.tabs
    }

    pub fn active_index(&self) -> usize {
        self.active_index
    }

    pub fn active_tab(&self) -> Option<&Tab> {
        self.tabs.get(self.active_index)
    }

    pub fn open_tab(&mut self, path: PathBuf) {
        if let Some(pos) = self.tabs.iter().position(|t| t.path == path) {
            self.active_index = pos;
        } else {
            let title = path
                .file_name()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| "Untitled".to_string());
            self.tabs.push(Tab {
                path: path.clone(),
                title,
            });
            self.active_index = self.tabs.len() - 1;
        }
        if self.history.get(self.history_pos) != Some(&path) {
            self.history.truncate(self.history_pos + 1);
            self.history.push(path);
            self.history_pos = self.history.len() - 1;
        }
    }

    pub fn close_tab(&mut self, index: usize) {
        if self.tabs.len() > 1 && index < self.tabs.len() {
            self.tabs.remove(index);
            if self.active_index >= self.tabs.len() {
                self.active_index = self.tabs.len() - 1;
            }
        }
    }

    pub fn back(&mut self) -> Option<&PathBuf> {
        if self.history_pos > 0 {
            self.history_pos -= 1;
            let path = self.history.get(self.history_pos)?;
            if let Some(pos) = self.tabs.iter().position(|t| t.path == *path) {
                self.active_index = pos;
            }
            Some(path)
        } else {
            None
        }
    }

    pub fn forward(&mut self) -> Option<&PathBuf> {
        if self.history_pos + 1 < self.history.len() {
            self.history_pos += 1;
            let path = self.history.get(self.history_pos)?;
            if let Some(pos) = self.tabs.iter().position(|t| t.path == *path) {
                self.active_index = pos;
            }
            Some(path)
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_tab_manager_lifecycle() {
        let mut tm = TabManager::new(PathBuf::from("a.md"));
        assert_eq!(tm.tabs().len(), 1);
        assert_eq!(tm.active_tab().unwrap().path, PathBuf::from("a.md"));

        tm.open_tab(PathBuf::from("b.md"));
        assert_eq!(tm.tabs().len(), 2);
        assert_eq!(tm.active_tab().unwrap().path, PathBuf::from("b.md"));

        // Opening existing tab focuses it without duplicating
        tm.open_tab(PathBuf::from("a.md"));
        assert_eq!(tm.tabs().len(), 2);
        assert_eq!(tm.active_index(), 0);

        // Back / Forward navigation
        assert_eq!(tm.back().unwrap(), &PathBuf::from("b.md"));
        assert_eq!(tm.forward().unwrap(), &PathBuf::from("a.md"));

        // Close tab
        tm.close_tab(1);
        assert_eq!(tm.tabs().len(), 1);
    }
}
