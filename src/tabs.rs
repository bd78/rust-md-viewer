//! Tab management and navigation history (port of app.py tab model - T4.1), with bounded history.

use std::path::PathBuf;

const MAX_HISTORY: usize = 200;

#[derive(Debug, Clone, PartialEq)]
pub struct Tab {
    pub path: Option<PathBuf>,
    pub title: String,
    pub history: Vec<PathBuf>,
    pub forward: Vec<PathBuf>,
    pub scroll: f32,
}

#[derive(Debug, Clone)]
pub struct TabManager {
    tabs: Vec<Tab>,
    active_index: usize,
}

impl TabManager {
    pub fn new(initial_path: Option<PathBuf>) -> Self {
        let title = initial_path
            .as_ref()
            .and_then(|p| p.file_name())
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "md-view".to_string());

        let history = initial_path.as_ref().cloned().into_iter().collect();
        let tab = Tab {
            path: initial_path,
            title,
            history,
            forward: Vec::new(),
            scroll: 0.0,
        };
        Self {
            tabs: vec![tab],
            active_index: 0,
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

    pub fn active_tab_mut(&mut self) -> Option<&mut Tab> {
        self.tabs.get_mut(self.active_index)
    }

    pub fn open_path(&mut self, path: PathBuf) {
        let canonical = dunce::canonicalize(&path).unwrap_or(path);
        let title = canonical
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Untitled".to_string());

        if let Some(pos) = self
            .tabs
            .iter()
            .position(|t| t.path.as_ref() == Some(&canonical))
        {
            self.active_index = pos;
        } else if self.tabs.len() == 1 && self.tabs[0].path.is_none() {
            // Reuse empty Start tab
            let tab = &mut self.tabs[0];
            tab.path = Some(canonical.clone());
            tab.title = title;
            tab.history.push(canonical);
            tab.forward.clear();
        } else {
            // Insert after active tab
            let insert_pos = self.active_index + 1;
            let tab = Tab {
                path: Some(canonical.clone()),
                title,
                history: vec![canonical.clone()],
                forward: Vec::new(),
                scroll: 0.0,
            };
            self.tabs.insert(insert_pos, tab);
            self.active_index = insert_pos;
        }

        // Bound history
        if let Some(active) = self.tabs.get_mut(self.active_index) {
            if active.history.len() > MAX_HISTORY {
                let drain_count = active.history.len() - MAX_HISTORY;
                active.history.drain(..drain_count);
            }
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

    pub fn select_tab(&mut self, index: usize) {
        if index < self.tabs.len() {
            self.active_index = index;
        }
    }

    pub fn back(&mut self) -> Option<PathBuf> {
        let tab = self.tabs.get_mut(self.active_index)?;
        if tab.history.len() > 1 {
            let current = tab.history.pop()?;
            tab.forward.push(current);
            let prev = tab.history.last()?.clone();
            tab.path = Some(prev.clone());
            Some(prev)
        } else {
            None
        }
    }

    pub fn forward(&mut self) -> Option<PathBuf> {
        let tab = self.tabs.get_mut(self.active_index)?;
        if let Some(next) = tab.forward.pop() {
            tab.history.push(next.clone());
            tab.path = Some(next.clone());
            Some(next)
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_tab_manager_lifecycle_t41() {
        let tmp = tempfile::tempdir().unwrap();
        let a = tmp.path().join("a.md");
        let b = tmp.path().join("b.md");
        std::fs::write(&a, b"a").unwrap();
        std::fs::write(&b, b"b").unwrap();

        let mut tm = TabManager::new(None);
        assert_eq!(tm.tabs().len(), 1);
        assert!(tm.active_tab().unwrap().path.is_none());

        tm.open_path(a.clone());
        assert_eq!(tm.tabs().len(), 1);
        let canonical_a = dunce::canonicalize(&a).unwrap();
        assert_eq!(
            tm.active_tab().unwrap().path.as_ref().unwrap(),
            &canonical_a
        );

        tm.open_path(b.clone());
        assert_eq!(tm.tabs().len(), 2);
        let canonical_b = dunce::canonicalize(&b).unwrap();
        assert_eq!(
            tm.active_tab().unwrap().path.as_ref().unwrap(),
            &canonical_b
        );

        // Back / Forward navigation on the active tab
        tm.active_tab_mut().unwrap().history = vec![canonical_a.clone(), canonical_b.clone()];
        let prev = tm.back();
        assert_eq!(prev.unwrap(), canonical_a);
        let next = tm.forward();
        assert_eq!(next.unwrap(), canonical_b);

        // Close tab
        tm.close_tab(1);
        assert_eq!(tm.tabs().len(), 1);
    }
}
