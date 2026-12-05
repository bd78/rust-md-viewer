//! Single instance: hand new files to the window that is already open (single_instance.py).
//!
//! The window owner holds a per-user lock (`instance.lock`) and listens on a loopback port
//! recorded with a random token in `instance.json`, both in the per-user data folder. A later
//! launch sends its paths there and exits when the owner answers `ok`. The token stops anything
//! else on the machine from driving the window; whatever arrives is still treated as hostile.

use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{self, Read, Write};
use std::net::{Ipv4Addr, Shutdown, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::config::APP_NAME;

/// The most a hand-off message may hold. A whole Windows command line fits many times over.
const MAX_MESSAGE: usize = 1 << 20;
/// How long the owner waits for one message (single_instance.py's `settimeout(5)`).
const SERVE_TIMEOUT: Duration = Duration::from_secs(5);
/// How long a later launch waits for the owner's answer.
const HAND_OFF_TIMEOUT: Duration = Duration::from_secs(2);
/// Pause between hand-off attempts while the owner starts up (cli.py's `sleep(0.2)`).
const RETRY_PAUSE: Duration = Duration::from_millis(200);
/// `instance.json` holds a port, a token and a pid: anything larger is not ours.
const MAX_RECORD: u64 = 4096;

fn instance_file(dir: &Path) -> PathBuf {
    dir.join("instance.json")
}

fn warn(text: &str) {
    // Nowhere left to report a failed write.
    let _ = writeln!(io::stderr(), "{APP_NAME}: {text}");
}

/// The launch that owns the window. Keep it alive while the window is open: dropping a `Locked`
/// owner releases the lock.
#[derive(Debug)]
pub enum Owner {
    Locked(File),
    /// No lock could be taken for a reason other than another owner: open a window anyway.
    Unlocked,
}

/// Takes the per-user lock that marks the window owner; `None` if another launch holds it.
///
/// Launches that start together (several files opened at once from Explorer) would all find no
/// running window; the lock lets exactly one become it. The OS drops the lock when its process
/// exits, so a crash never leaves it stale.
pub fn instance_lock(dir: &Path) -> Option<Owner> {
    let file = match OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(dir.join("instance.lock"))
    {
        Ok(f) => f,
        // No lock file possible: every launch may own a window.
        Err(_) => return Some(Owner::Unlocked),
    };
    match file.try_lock() {
        Ok(()) => Some(Owner::Locked(file)),
        Err(TryLockError::WouldBlock) => None,
        // Any other failure would make every launch wait for an owner that never comes.
        Err(TryLockError::Error(e)) => {
            warn(&format!("cannot take the instance lock ({e})"));
            Some(Owner::Unlocked)
        }
    }
}

/// What the launch does after trying the running window.
#[derive(Debug)]
pub enum Launch {
    /// The running window took the paths: exit.
    HandedOff,
    /// Every path vanished while waiting for the owner: exit with an error.
    NothingLeft,
    /// Open a window. `None` when the launch does not own the lock (another window holds it,
    /// or `--new-window`).
    Window(Option<Owner>),
}

/// Gives `paths` to a running window, or decides this launch opens one (cli.py's hand-off loop).
///
/// While the owner is still starting, keeps trying until its listener answers: the lock is
/// released if the owner dies, so the wait ends, and giving up early would open a second window.
/// A path deleted meanwhile is reported through `gone` and dropped, since the owner would answer
/// `empty` for ever.
pub fn launch(
    dir: &Path,
    paths: &mut Vec<PathBuf>,
    new_window: bool,
    gone: &mut dyn FnMut(&Path),
) -> Launch {
    if new_window {
        return Launch::Window(None);
    }
    let mut owner = instance_lock(dir);
    // A message the owner would refuse can never be handed off: waiting for it would not end.
    if paths.is_empty() || message(&"x".repeat(64), paths).len() > MAX_MESSAGE {
        return Launch::Window(owner);
    }
    loop {
        if hand_off(dir, paths, HAND_OFF_TIMEOUT) {
            return Launch::HandedOff;
        }
        if owner.is_some() {
            return Launch::Window(owner);
        }
        paths.retain(|p| {
            let keep = p.exists();
            if !keep {
                gone(p);
            }
            keep
        });
        if paths.is_empty() {
            return Launch::NothingLeft;
        }
        thread::sleep(RETRY_PAUSE);
        owner = instance_lock(dir);
    }
}

fn message(token: &str, paths: &[PathBuf]) -> Vec<u8> {
    // shortcut: a non-UTF-8 path (Unix only) is sent lossily and so not found by the owner,
    // which answers `empty`; this launch then reports it gone. Upgrade if such names matter.
    let paths: Vec<String> = paths
        .iter()
        .map(|p| p.to_string_lossy().into_owned())
        .collect();
    json!({ "token": token, "paths": paths })
        .to_string()
        .into_bytes()
}

/// The port and token of the running window, if its record is readable.
fn read_record(dir: &Path) -> Option<(u16, String)> {
    let mut text = String::new();
    File::open(instance_file(dir))
        .ok()?
        .take(MAX_RECORD)
        .read_to_string(&mut text)
        .ok()?;
    let record: Value = serde_json::from_str(&text).ok()?;
    let port = u16::try_from(record.get("port")?.as_u64()?).ok()?;
    let token = record.get("token")?.as_str()?.to_string();
    Some((port, token))
}

/// Asks a running window to open `paths`; true when it accepted (single_instance.py's
/// `hand_off`). A missing or stale record, or no answer, is false.
fn hand_off(dir: &Path, paths: &[PathBuf], timeout: Duration) -> bool {
    let Some((port, token)) = read_record(dir) else {
        return false;
    };
    let send = || -> io::Result<bool> {
        let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
        let mut stream = TcpStream::connect_timeout(&addr, timeout)?;
        stream.set_read_timeout(Some(timeout))?;
        stream.set_write_timeout(Some(timeout))?;
        stream.write_all(&message(&token, paths))?;
        // End of message: the owner reads up to here.
        stream.shutdown(Shutdown::Write)?;
        let mut reply = Vec::new();
        stream.take(16).read_to_end(&mut reply)?;
        Ok(reply.starts_with(b"ok"))
    };
    send().unwrap_or(false)
}

/// What a received message asks for.
#[derive(Debug, PartialEq)]
enum Request {
    /// Not a JSON object: dropped without an answer.
    Garbage,
    /// Missing or wrong token.
    Denied,
    /// The paths that exist, absolute only; possibly none.
    Open(Vec<PathBuf>),
}

/// Compares in time independent of where the strings differ.
fn same_token(a: &str, b: &str) -> bool {
    a.len() == b.len()
        && a.bytes()
            .zip(b.bytes())
            .fold(0u8, |acc, (x, y)| acc | (x ^ y))
            == 0
}

fn parse_request(bytes: &[u8], token: &str) -> Request {
    let Ok(Value::Object(message)) = serde_json::from_slice::<Value>(bytes) else {
        return Request::Garbage;
    };
    match message.get("token").and_then(Value::as_str) {
        Some(sent) if same_token(sent, token) => {}
        _ => return Request::Denied,
    }
    let paths = message
        .get("paths")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(PathBuf::from)
                // Relative paths would resolve against this process's folder, not the sender's.
                .filter(|p| p.is_absolute() && p.exists())
                .collect()
        })
        .unwrap_or_default();
    Request::Open(paths)
}

/// Reads one message: up to the sender's end of stream, `MAX_MESSAGE` bytes and `deadline`.
fn read_message(reader: &mut impl Read, deadline: Instant) -> Option<Vec<u8>> {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        if Instant::now() > deadline {
            return None;
        }
        match reader.read(&mut chunk) {
            Ok(0) => return Some(buf),
            Ok(n) => {
                if buf.len() + n > MAX_MESSAGE {
                    return None;
                }
                buf.extend_from_slice(chunk.get(..n)?);
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(_) => return None,
        }
    }
}

type OpenPaths = dyn Fn(Vec<PathBuf>) + Send;

fn serve_one(mut stream: TcpStream, token: &str, open: &OpenPaths) -> io::Result<()> {
    stream.set_read_timeout(Some(SERVE_TIMEOUT))?;
    stream.set_write_timeout(Some(SERVE_TIMEOUT))?;
    let Some(bytes) = read_message(&mut stream, Instant::now() + SERVE_TIMEOUT) else {
        return Ok(());
    };
    match parse_request(&bytes, token) {
        Request::Garbage => Ok(()),
        Request::Denied => stream.write_all(b"denied"),
        Request::Open(paths) => {
            // Answer before opening: opening can outlast the sender's timeout, and a sender
            // that gives up opens a second window.
            stream.write_all(if paths.is_empty() { b"empty" } else { b"ok" })?;
            drop(stream);
            if !paths.is_empty() {
                open(paths);
            }
            Ok(())
        }
    }
}

/// The owner's loopback listener (single_instance.py's `InstanceServer`).
pub struct InstanceServer {
    port: u16,
    record: PathBuf,
    closed: Arc<AtomicBool>,
}

impl InstanceServer {
    /// Listens on a random loopback port, records it in `dir`, and calls `open` with the paths
    /// each accepted message brings, on the listener's thread.
    pub fn start(dir: &Path, open: impl Fn(Vec<PathBuf>) + Send + 'static) -> io::Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let port = listener.local_addr()?.port();
        let mut bytes = [0u8; 16];
        getrandom::getrandom(&mut bytes).map_err(|e| io::Error::other(e.to_string()))?;
        let token = hex::encode(bytes);
        let record = instance_file(dir);
        let payload = json!({ "port": port, "token": token, "pid": std::process::id() });
        // Without the record later launches open their own windows, as before.
        let _ = fs::write(&record, payload.to_string());
        let closed = Arc::new(AtomicBool::new(false));
        let stop = Arc::clone(&closed);
        thread::Builder::new()
            .name("mdview-instance".into())
            .spawn(move || {
                for conn in listener.incoming() {
                    if stop.load(Ordering::SeqCst) {
                        return;
                    }
                    match conn {
                        // One bad connection must not end the listener.
                        Ok(stream) => {
                            let _ = serve_one(stream, &token, &open);
                        }
                        // A failing accept is retried, not spun on.
                        Err(_) => thread::sleep(Duration::from_millis(50)),
                    }
                }
            })?;
        Ok(Self {
            port,
            record,
            closed,
        })
    }

    /// Stops listening and removes the record, unless a later window has replaced it.
    pub fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
        // Wakes the accept loop so it sees `closed`.
        let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, self.port));
        let _ = TcpStream::connect_timeout(&addr, Duration::from_millis(200));
        let ours = fs::read_to_string(&self.record)
            .ok()
            .and_then(|text| serde_json::from_str::<Value>(&text).ok())
            .and_then(|record| record.get("pid")?.as_u64())
            == Some(u64::from(std::process::id()));
        if ours {
            let _ = fs::remove_file(&self.record);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    fn doc(dir: &Path, name: &str) -> PathBuf {
        let path = dir.join(name);
        fs::write(&path, "# x").unwrap();
        dunce::canonicalize(path).unwrap()
    }

    fn server(dir: &Path) -> (InstanceServer, mpsc::Receiver<Vec<PathBuf>>) {
        let (tx, rx) = mpsc::channel();
        let server = InstanceServer::start(dir, move |paths| {
            let _ = tx.send(paths);
        })
        .unwrap();
        (server, rx)
    }

    /// Sends raw bytes to the server and returns its answer.
    fn raw(dir: &Path, bytes: &[u8]) -> Vec<u8> {
        let (port, _) = read_record(dir).unwrap();
        let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        let _ = stream.write_all(bytes);
        let _ = stream.shutdown(Shutdown::Write);
        let mut reply = Vec::new();
        let _ = stream.read_to_end(&mut reply);
        reply
    }

    #[test]
    fn only_one_launch_owns_the_window() {
        let dir = tempfile::tempdir().unwrap();
        let first = instance_lock(dir.path());
        assert!(matches!(first, Some(Owner::Locked(_))));
        // A second launch must hand off.
        assert!(instance_lock(dir.path()).is_none());
        // The owner quits, and the next launch takes over: a dead owner leaves no stale lock.
        drop(first);
        assert!(matches!(instance_lock(dir.path()), Some(Owner::Locked(_))));
    }

    #[test]
    fn a_lock_file_that_cannot_be_opened_still_opens_a_window() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("no-such-folder");
        assert!(matches!(instance_lock(&missing), Some(Owner::Unlocked)));
    }

    #[test]
    fn round_trip_opens_the_paths_in_the_running_window() {
        let dir = tempfile::tempdir().unwrap();
        let docs = vec![doc(dir.path(), "a.md"), doc(dir.path(), "b.md")];
        let (server, rx) = server(dir.path());
        assert!(hand_off(dir.path(), &docs, HAND_OFF_TIMEOUT));
        assert_eq!(rx.recv_timeout(Duration::from_secs(5)).unwrap(), docs);
        server.close();
    }

    #[test]
    fn a_slow_open_still_counts_as_handed_off() {
        let dir = tempfile::tempdir().unwrap();
        let docs = vec![doc(dir.path(), "a.md")];
        // Longer than the sender waits: the answer must come before the open.
        let server =
            InstanceServer::start(dir.path(), |_| thread::sleep(Duration::from_millis(1500)))
                .unwrap();
        assert!(hand_off(dir.path(), &docs, Duration::from_millis(500)));
        server.close();
    }

    #[test]
    fn missing_and_relative_paths_are_dropped_and_answered_empty() {
        let dir = tempfile::tempdir().unwrap();
        let (server, rx) = server(dir.path());
        let gone = vec![dir.path().join("gone.md"), PathBuf::from("a.md")];
        assert!(!hand_off(dir.path(), &gone, HAND_OFF_TIMEOUT));
        let (_, token) = read_record(dir.path()).unwrap();
        assert_eq!(raw(dir.path(), &message(&token, &gone)), b"empty".to_vec());
        assert!(rx.try_recv().is_err());
        server.close();
    }

    #[test]
    fn a_wrong_token_is_denied_and_opens_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let docs = vec![doc(dir.path(), "a.md")];
        let (server, rx) = server(dir.path());
        assert_eq!(raw(dir.path(), &message("nope", &docs)), b"denied".to_vec());
        assert_eq!(
            raw(dir.path(), br#"{"paths": ["/a.md"]}"#),
            b"denied".to_vec()
        );
        assert!(rx.try_recv().is_err());
        server.close();
    }

    #[test]
    fn garbage_and_oversized_messages_get_no_answer_and_the_server_keeps_going() {
        let dir = tempfile::tempdir().unwrap();
        let docs = vec![doc(dir.path(), "a.md")];
        let (server, rx) = server(dir.path());
        assert!(raw(dir.path(), b"\xff\x00 not json").is_empty());
        assert!(raw(dir.path(), b"[1, 2]").is_empty());
        assert!(raw(dir.path(), &vec![b' '; MAX_MESSAGE + 1]).is_empty());
        assert!(hand_off(dir.path(), &docs, HAND_OFF_TIMEOUT));
        assert_eq!(rx.recv_timeout(Duration::from_secs(5)).unwrap(), docs);
        server.close();
    }

    #[test]
    fn parse_request_validates_every_field() {
        let dir = tempfile::tempdir().unwrap();
        let a = doc(dir.path(), "a.md");
        let a_str = a.to_string_lossy().into_owned();
        assert_eq!(parse_request(b"", "t"), Request::Garbage);
        assert_eq!(parse_request(b"\"t\"", "t"), Request::Garbage);
        assert_eq!(parse_request(br#"{"token": 1}"#, "t"), Request::Denied);
        assert_eq!(parse_request(br#"{"token": "tt"}"#, "t"), Request::Denied);
        assert_eq!(
            parse_request(br#"{"token": "t", "paths": "x"}"#, "t"),
            Request::Open(vec![])
        );
        let mixed = json!({ "token": "t", "paths": [1, null, a_str, "rel.md"] }).to_string();
        assert_eq!(parse_request(mixed.as_bytes(), "t"), Request::Open(vec![a]));
    }

    #[test]
    fn a_stale_record_is_not_a_running_window() {
        let dir = tempfile::tempdir().unwrap();
        let docs = vec![doc(dir.path(), "a.md")];
        // A port nothing listens on any more.
        let port = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let record = json!({ "port": port, "token": "t", "pid": 1 }).to_string();
        fs::write(instance_file(dir.path()), record).unwrap();
        assert!(!hand_off(dir.path(), &docs, Duration::from_millis(500)));
        // Garbage records and no record are not one either.
        fs::write(instance_file(dir.path()), "{").unwrap();
        assert!(!hand_off(dir.path(), &docs, HAND_OFF_TIMEOUT));
        fs::remove_file(instance_file(dir.path())).unwrap();
        assert!(!hand_off(dir.path(), &docs, HAND_OFF_TIMEOUT));
        // With no owner, the launch owns the window.
        let mut paths = docs.clone();
        let launched = launch(dir.path(), &mut paths, false, &mut |_| {});
        assert!(matches!(launched, Launch::Window(Some(Owner::Locked(_)))));
    }

    #[test]
    fn launch_hands_off_to_the_running_window() {
        let dir = tempfile::tempdir().unwrap();
        let docs = vec![doc(dir.path(), "a.md")];
        let _owner = instance_lock(dir.path()).unwrap();
        let (server, rx) = server(dir.path());
        let mut paths = docs.clone();
        let launched = launch(dir.path(), &mut paths, false, &mut |_| {});
        assert!(matches!(launched, Launch::HandedOff));
        assert_eq!(rx.recv_timeout(Duration::from_secs(5)).unwrap(), docs);
        server.close();
    }

    #[test]
    fn launch_stops_retrying_when_every_file_is_gone() {
        let dir = tempfile::tempdir().unwrap();
        // Someone else owns the window but does not answer (still starting up).
        let _owner = instance_lock(dir.path()).unwrap();
        let mut paths = vec![dir.path().join("deleted.md")];
        let mut reported = Vec::new();
        let launched = launch(dir.path(), &mut paths, false, &mut |p| {
            reported.push(p.to_path_buf())
        });
        assert!(matches!(launched, Launch::NothingLeft));
        assert_eq!(reported, vec![dir.path().join("deleted.md")]);
    }

    #[test]
    fn new_window_neither_locks_nor_hands_off() {
        let dir = tempfile::tempdir().unwrap();
        let docs = vec![doc(dir.path(), "a.md")];
        let (server, rx) = server(dir.path());
        let mut paths = docs.clone();
        assert!(matches!(
            launch(dir.path(), &mut paths, true, &mut |_| {}),
            Launch::Window(None)
        ));
        assert!(rx.try_recv().is_err());
        // The lock is still free for a launch without the option.
        assert!(instance_lock(dir.path()).is_some());
        server.close();
    }

    #[test]
    fn close_removes_only_its_own_record() {
        let dir = tempfile::tempdir().unwrap();
        let (first, _rx) = server(dir.path());
        first.close();
        assert!(!instance_file(dir.path()).exists());
        // A later window replaced the record: closing the earlier one leaves it.
        let (second, _rx2) = server(dir.path());
        let other = json!({ "port": 1, "token": "t", "pid": u64::from(std::process::id()) + 1 });
        fs::write(instance_file(dir.path()), other.to_string()).unwrap();
        second.close();
        assert!(instance_file(dir.path()).exists());
    }
}
