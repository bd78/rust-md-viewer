//! One tab's Back and Forward lists and scroll position (app.py's `Tab.history`/`Tab.forward`/
//! `Tab.scroll`, `show`, `go_back` and `go_forward`). Pure: the host owns one per tab and
//! repaints after a move.

use std::path::{Path, PathBuf};

/// Python keeps the lists unbounded; this keeps a very long session from growing them forever.
const MAX_HISTORY: usize = 1000;

#[derive(Debug, Default, Clone, PartialEq)]
pub struct History {
    back: Vec<PathBuf>,
    forward: Vec<PathBuf>,
    /// Where the page is scrolled to, as a fraction of its scrollable height (0 = top). Every
    /// move starts at the top, as app.py's do.
    pub scroll: f64,
    /// Names the tab for its whole life: two tabs can show the same document.
    pub id: u64,
}

impl History {
    /// The tab moves from `from` to `to` by a new navigation (a followed link): `from` goes on
    /// the Back list and Forward is cleared. Showing the same document again records nothing in
    /// the lists, but still starts at the top.
    pub fn visit(&mut self, from: &Path, to: &Path) {
        self.scroll = 0.0;
        if from != to {
            push_bounded(&mut self.back, from.to_path_buf());
            self.forward.clear();
        }
    }

    /// The document to show instead of `current`, which goes on the Forward list.
    pub fn back(&mut self, current: &Path) -> Option<PathBuf> {
        let target = self.back.pop()?;
        push_bounded(&mut self.forward, current.to_path_buf());
        self.scroll = 0.0;
        Some(target)
    }

    /// The document to show instead of `current`, which goes back on the Back list.
    pub fn forward(&mut self, current: &Path) -> Option<PathBuf> {
        let target = self.forward.pop()?;
        push_bounded(&mut self.back, current.to_path_buf());
        self.scroll = 0.0;
        Some(target)
    }

    pub fn can_go_back(&self) -> bool {
        !self.back.is_empty()
    }
}

fn push_bounded(list: &mut Vec<PathBuf>, path: PathBuf) {
    if list.len() >= MAX_HISTORY {
        list.remove(0);
    }
    list.push(path);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(name: &str) -> PathBuf {
        PathBuf::from(name)
    }

    #[test]
    fn back_and_forward_move_between_the_lists() {
        let mut h = History::default();
        assert!(!h.can_go_back());
        assert_eq!(h.back(&p("a")), None);
        assert_eq!(h.forward(&p("a")), None);
        h.visit(&p("a"), &p("b"));
        h.visit(&p("b"), &p("c"));
        assert!(h.can_go_back());
        assert_eq!(h.back(&p("c")), Some(p("b")));
        assert_eq!(h.back(&p("b")), Some(p("a")));
        assert!(!h.can_go_back());
        assert_eq!(h.back(&p("a")), None);
        assert_eq!(h.forward(&p("a")), Some(p("b")));
        assert_eq!(h.forward(&p("b")), Some(p("c")));
        assert_eq!(h.forward(&p("c")), None);
        assert_eq!(h.back(&p("c")), Some(p("b")));
    }

    #[test]
    fn a_new_navigation_clears_forward() {
        let mut h = History::default();
        h.visit(&p("a"), &p("b"));
        assert_eq!(h.back(&p("b")), Some(p("a")));
        h.visit(&p("a"), &p("d"));
        assert_eq!(h.forward(&p("d")), None);
        assert_eq!(h.back(&p("d")), Some(p("a")));
    }

    #[test]
    fn showing_the_same_document_records_nothing() {
        let mut h = History::default();
        h.visit(&p("a"), &p("b"));
        h.back(&p("b"));
        h.visit(&p("a"), &p("a"));
        assert!(!h.can_go_back());
        assert_eq!(h.forward(&p("a")), Some(p("b")));
    }

    #[test]
    fn the_lists_are_bounded_and_drop_the_oldest() {
        let mut h = History::default();
        for i in 0..=MAX_HISTORY {
            h.visit(&p(&i.to_string()), &p(&(i + 1).to_string()));
        }
        assert_eq!(h.back.len(), MAX_HISTORY);
        assert_eq!(h.back.first(), Some(&p("1")));
        assert_eq!(h.back.last(), Some(&p(&MAX_HISTORY.to_string())));
    }
}
