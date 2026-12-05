//! File watching (app.py's `_watch_loop`): which open files changed on disk since they were
//! last shown. The polling thread lives in `host.rs`; this is the decision, kept pure.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// How often the open files are checked (app.py's `_stop.wait(0.7)`).
pub const POLL: Duration = Duration::from_millis(700);
/// How long a changed file must hold still before it is read (app.py's `time.sleep(0.15)`).
pub const SETTLE: Duration = Duration::from_millis(150);

/// What a file looked like: its modification time (`None` when it cannot be read) and length.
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
}

/// The files of `watched` (each with its state when last shown) that changed, then held still
/// across `wait`, with their new state. A file that is gone or unreadable is no change: it is
/// shown again once it is back. One still being written is left for the next poll. `stat`
/// reads a file's state; `wait` waits SETTLE (both are parameters so tests need no clock).
pub fn poll(
    watched: &[(PathBuf, FileState)],
    stat: impl Fn(&Path) -> FileState,
    wait: impl Fn(),
) -> Vec<(PathBuf, FileState)> {
    let mut changed = Vec::new();
    for (path, known) in watched {
        let now = stat(path);
        if now.modified.is_none() || now == *known {
            continue;
        }
        wait();
        if stat(path) == now {
            changed.push((path.clone(), now));
        }
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    fn at(secs: u64, len: u64) -> FileState {
        FileState {
            modified: Some(SystemTime::UNIX_EPOCH + Duration::from_secs(secs)),
            len,
        }
    }

    const GONE: FileState = FileState {
        modified: None,
        len: 0,
    };

    #[test]
    fn reports_changed_files_only() {
        let watched = vec![
            (PathBuf::from("same"), at(1, 1)),
            (PathBuf::from("newer"), at(1, 1)),
            (PathBuf::from("longer"), at(1, 1)),
            (PathBuf::from("gone"), at(1, 1)),
        ];
        let waits = Cell::new(0);
        let stat = |p: &Path| match p.to_str() {
            Some("newer") => at(2, 1),
            Some("longer") => at(1, 2),
            Some("gone") => GONE,
            _ => at(1, 1),
        };
        let changed = poll(&watched, stat, || waits.set(waits.get() + 1));
        assert_eq!(
            changed,
            vec![
                (PathBuf::from("newer"), at(2, 1)),
                (PathBuf::from("longer"), at(1, 2)),
            ]
        );
        // Waited once per changed file, never for an unchanged or missing one.
        assert_eq!(waits.get(), 2);
    }

    #[test]
    fn a_file_still_being_written_waits_for_the_next_poll() {
        let watched = vec![(PathBuf::from("a"), at(1, 1))];
        let writing = Cell::new(1);
        let stat = |_: &Path| at(2, writing.get());
        assert!(poll(&watched, stat, || writing.set(2)).is_empty());
        // Next poll: it held still.
        assert_eq!(
            poll(&watched, stat, || {}),
            vec![(PathBuf::from("a"), at(2, 2))]
        );
    }

    #[test]
    fn sees_a_real_file_change() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.md");
        fs::write(&path, b"hello").unwrap();
        let watched = vec![(path.clone(), FileState::inspect(&path))];
        assert!(poll(&watched, FileState::inspect, || {}).is_empty());
        fs::write(&path, b"hello world").unwrap();
        let changed = poll(&watched, FileState::inspect, || {});
        assert_eq!(changed, vec![(path.clone(), FileState::inspect(&path))]);
        fs::remove_file(&path).unwrap();
        assert!(poll(&watched, FileState::inspect, || {}).is_empty());
    }
}
