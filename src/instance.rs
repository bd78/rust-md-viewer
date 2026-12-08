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
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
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
/// Connections served at once, one thread each. Any local process can connect, so this bounds
/// the threads silent clients can pin (each for up to `SERVE_TIMEOUT`). 16 covers Explorer
/// opening 15 files at once (its default before it asks); a launch turned away retries after
/// `RETRY_PAUSE`. shortcut: a flood of silent clients still delays hand-offs, revisit if a
/// real launch is ever seen being turned away.
const MAX_CONNECTIONS: usize = 16;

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
    // A name that is not UTF-8 (Unix) cannot travel in the JSON message unchanged.
    if paths.is_empty()
        || paths.iter().any(|p| p.to_str().is_none())
        || message(&"x".repeat(64), paths).len() > MAX_MESSAGE
    {
        return Launch::Window(owner);
    }
    loop {
        // Only the lock holder serves hand-offs, and the OS frees the lock when it dies: holding
        // it means any record is a crashed owner's, whose port could cost the whole timeout.
        if matches!(owner, Some(Owner::Locked(_))) {
            return Launch::Window(owner);
        }
        if hand_off(dir, paths, HAND_OFF_TIMEOUT) {
            // The owner drops a path that vanished before it looked: say so here.
            for p in paths.iter().filter(|p| !p.exists()) {
                gone(p);
            }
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
    // `launch` hands off only UTF-8 paths, so nothing is lost here.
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
fn read_message(stream: &mut TcpStream, deadline: Instant) -> Option<Vec<u8>> {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        // Each read waits only for what is left, so a trickling sender cannot outlast it.
        let left = deadline
            .checked_duration_since(Instant::now())
            .filter(|d| !d.is_zero())?;
        stream.set_read_timeout(Some(left)).ok()?;
        match stream.read(&mut chunk) {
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

/// Holds one of the `MAX_CONNECTIONS` slots and frees it on drop, unwinding included.
struct SlotGuard(Arc<AtomicUsize>);

impl Drop for SlotGuard {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// The owner's loopback listener (single_instance.py's `InstanceServer`).
pub struct InstanceServer {
    port: u16,
    token: String,
    dir: PathBuf,
    closed: Arc<AtomicBool>,
}

impl InstanceServer {
    /// Listens on a random loopback port, records it in `dir`, and calls `open` with the paths
    /// each accepted message brings, one call at a time, on that connection's thread.
    ///
    /// Fails when the record cannot be written: later launches would wait for this window
    /// without finding it, so the caller must release the lock.
    pub fn start(dir: &Path, open: impl Fn(Vec<PathBuf>) + Send + 'static) -> io::Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let port = listener.local_addr()?.port();
        let mut bytes = [0u8; 16];
        getrandom::getrandom(&mut bytes).map_err(|e| io::Error::other(e.to_string()))?;
        let token = hex::encode(bytes);
        let record = instance_file(dir);
        let payload = json!({ "port": port, "token": token, "pid": std::process::id() });
        fs::write(&record, payload.to_string())?;
        let closed = Arc::new(AtomicBool::new(false));
        let stop = Arc::clone(&closed);
        let served: Arc<str> = token.as_str().into();
        // `open` only needs `Send`; the mutex shares it and keeps opens one at a time.
        let open = Arc::new(Mutex::new(open));
        let busy = Arc::new(AtomicUsize::new(0));
        thread::Builder::new()
            .name("mdview-instance".into())
            .spawn(move || {
                for conn in listener.incoming() {
                    if stop.load(Ordering::SeqCst) {
                        return;
                    }
                    match conn {
                        // Each on its own thread: a silent client must not hold up the next.
                        Ok(stream) => {
                            if busy.fetch_add(1, Ordering::SeqCst) >= MAX_CONNECTIONS {
                                busy.fetch_sub(1, Ordering::SeqCst);
                                continue;
                            }
                            let (slot, served, open) =
                                (Arc::clone(&busy), Arc::clone(&served), Arc::clone(&open));
                            let spawned = thread::Builder::new()
                                .name("mdview-instance-conn".into())
                                .spawn(move || {
                                    // Frees the slot even when the open panics and unwinds.
                                    let _slot = SlotGuard(slot);
                                    // One bad connection must not end the listener.
                                    let _ = serve_one(stream, &served, &move |paths| {
                                        // A panic in one open must not stop later ones.
                                        let open = open
                                            .lock()
                                            .unwrap_or_else(|poisoned| poisoned.into_inner());
                                        open(paths);
                                    });
                                });
                            if spawned.is_err() {
                                busy.fetch_sub(1, Ordering::SeqCst);
                            }
                        }
                        // A failing accept is retried, not spun on.
                        Err(_) => thread::sleep(Duration::from_millis(50)),
                    }
                }
            })?;
        Ok(Self {
            port,
            token,
            dir: dir.to_path_buf(),
            closed,
        })
    }

    /// Stops listening and removes the record, unless a later server has replaced it (by
    /// token, not pid: a later one may run in this same process).
    pub fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
        // Wakes the accept loop so it sees `closed`.
        let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, self.port));
        let _ = TcpStream::connect_timeout(&addr, Duration::from_millis(200));
        let ours = read_record(&self.dir).is_some_and(|(_, token)| token == self.token);
        if ours {
            let _ = fs::remove_file(instance_file(&self.dir));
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
    fn a_silent_client_does_not_hold_up_a_hand_off() {
        let dir = tempfile::tempdir().unwrap();
        let docs = vec![doc(dir.path(), "a.md")];
        let (server, rx) = server(dir.path());
        let (port, _) = read_record(dir.path()).unwrap();
        // Connected first and silent for longer than the sender waits.
        let _silent = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
        assert!(hand_off(dir.path(), &docs, HAND_OFF_TIMEOUT));
        assert_eq!(rx.recv_timeout(Duration::from_secs(5)).unwrap(), docs);
        server.close();
    }

    /// Like `server`, but the open panics after reporting a path named `boom.md`.
    fn panicking_server(dir: &Path) -> (InstanceServer, mpsc::Receiver<Vec<PathBuf>>) {
        let (tx, rx) = mpsc::channel();
        let server = InstanceServer::start(dir, move |paths: Vec<PathBuf>| {
            let boom = paths.iter().any(|p| p.ends_with("boom.md"));
            let _ = tx.send(paths);
            if boom {
                panic!("test open panics");
            }
        })
        .unwrap();
        (server, rx)
    }

    #[test]
    fn a_panicking_open_frees_its_connection_slot() {
        let dir = tempfile::tempdir().unwrap();
        let boom = vec![doc(dir.path(), "boom.md")];
        let docs = vec![doc(dir.path(), "a.md")];
        let (server, rx) = panicking_server(dir.path());
        // As many panics as there are slots: a slot leaked by each would refuse the next sender.
        for _ in 0..MAX_CONNECTIONS {
            assert!(hand_off(dir.path(), &boom, HAND_OFF_TIMEOUT));
            assert_eq!(rx.recv_timeout(Duration::from_secs(5)).unwrap(), boom);
        }
        let deadline = Instant::now() + Duration::from_secs(5);
        while !hand_off(dir.path(), &docs, HAND_OFF_TIMEOUT) {
            assert!(Instant::now() < deadline, "every slot leaked");
            thread::sleep(RETRY_PAUSE);
        }
        assert_eq!(rx.recv_timeout(Duration::from_secs(5)).unwrap(), docs);
        server.close();
    }

    #[test]
    fn a_panicking_open_does_not_stop_later_opens() {
        let dir = tempfile::tempdir().unwrap();
        let boom = vec![doc(dir.path(), "boom.md")];
        let docs = vec![doc(dir.path(), "a.md")];
        let (server, rx) = panicking_server(dir.path());
        assert!(hand_off(dir.path(), &boom, HAND_OFF_TIMEOUT));
        // The panicking open has the lock now, so the next open queues behind the panic.
        assert_eq!(rx.recv_timeout(Duration::from_secs(5)).unwrap(), boom);
        assert!(hand_off(dir.path(), &docs, HAND_OFF_TIMEOUT));
        assert_eq!(rx.recv_timeout(Duration::from_secs(5)).unwrap(), docs);
        server.close();
    }

    #[test]
    fn connections_beyond_the_cap_are_turned_away_until_a_slot_frees() {
        let dir = tempfile::tempdir().unwrap();
        let docs = vec![doc(dir.path(), "a.md")];
        let (server, rx) = server(dir.path());
        let (port, _) = read_record(dir.path()).unwrap();
        let silent: Vec<TcpStream> = (0..MAX_CONNECTIONS)
            .map(|_| TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap())
            .collect();
        // Every slot is held: the next sender is turned away at once, not left waiting.
        let start = Instant::now();
        assert!(!hand_off(dir.path(), &docs, HAND_OFF_TIMEOUT));
        assert!(start.elapsed() < HAND_OFF_TIMEOUT, "{:?}", start.elapsed());
        // The slots come back once the silent clients leave.
        drop(silent);
        let deadline = Instant::now() + Duration::from_secs(5);
        while !hand_off(dir.path(), &docs, HAND_OFF_TIMEOUT) {
            assert!(Instant::now() < deadline);
            thread::sleep(RETRY_PAUSE);
        }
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
    fn a_dead_owners_record_does_not_delay_the_window() {
        let dir = tempfile::tempdir().unwrap();
        let docs = vec![doc(dir.path(), "a.md")];
        // The dead owner's port is taken again by something that never answers: a hand-off
        // would wait out its whole timeout.
        let silent = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = silent.local_addr().unwrap().port();
        let record = json!({ "port": port, "token": "t", "pid": u32::MAX }).to_string();
        fs::write(instance_file(dir.path()), record).unwrap();
        let start = Instant::now();
        let mut paths = docs.clone();
        let launched = launch(dir.path(), &mut paths, false, &mut |_| {});
        assert!(matches!(launched, Launch::Window(Some(Owner::Locked(_)))));
        assert!(
            start.elapsed() < HAND_OFF_TIMEOUT / 2,
            "{:?}",
            start.elapsed()
        );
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
        // A later server, here in this same process, replaced the record: closing the earlier
        // one leaves it.
        let (second, _rx2) = server(dir.path());
        let (third, _rx3) = server(dir.path());
        second.close();
        assert_eq!(read_record(dir.path()).unwrap().1, third.token);
        third.close();
        assert!(!instance_file(dir.path()).exists());
    }

    #[test]
    fn a_record_that_cannot_be_written_fails_the_start() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("no-such-folder");
        assert!(InstanceServer::start(&missing, |_| {}).is_err());
    }

    #[test]
    fn a_slow_sender_gets_no_more_than_the_deadline() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let addr = listener.local_addr().unwrap();
        // Connected but silent.
        let _sender = TcpStream::connect(addr).unwrap();
        let (mut stream, _) = listener.accept().unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let start = Instant::now();
        assert_eq!(
            read_message(&mut stream, start + Duration::from_millis(200)),
            None
        );
        assert!(
            start.elapsed() < Duration::from_secs(2),
            "{:?}",
            start.elapsed()
        );
    }

    /// An owner stand-in that answers `ok` to anything, as a real one does when at least one
    /// path still exists.
    fn ok_owner(dir: &Path) {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let record = json!({ "port": port, "token": "t", "pid": 1 }).to_string();
        fs::write(instance_file(dir), record).unwrap();
        thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let _ = read_message(&mut stream, Instant::now() + SERVE_TIMEOUT);
                let _ = stream.write_all(b"ok");
            }
        });
    }

    #[test]
    fn a_path_gone_by_the_hand_off_is_reported() {
        let dir = tempfile::tempdir().unwrap();
        let kept = doc(dir.path(), "a.md");
        let _owner = instance_lock(dir.path()).unwrap();
        ok_owner(dir.path());
        let mut paths = vec![kept, dir.path().join("deleted.md")];
        let mut reported = Vec::new();
        let launched = launch(dir.path(), &mut paths, false, &mut |p| {
            reported.push(p.to_path_buf())
        });
        assert!(matches!(launched, Launch::HandedOff));
        assert_eq!(reported, vec![dir.path().join("deleted.md")]);
    }

    #[test]
    fn a_path_that_is_not_utf8_opens_its_own_window() {
        #[cfg(unix)]
        let odd = {
            use std::os::unix::ffi::OsStrExt;
            PathBuf::from(std::ffi::OsStr::from_bytes(b"/tmp/a\xff.md"))
        };
        #[cfg(windows)]
        let odd = {
            use std::os::windows::ffi::OsStringExt;
            let mut wide: Vec<u16> = r"C:\a".encode_utf16().collect();
            wide.push(0xD800);
            PathBuf::from(std::ffi::OsString::from_wide(&wide))
        };
        assert!(odd.to_str().is_none());
        let dir = tempfile::tempdir().unwrap();
        let _owner = instance_lock(dir.path()).unwrap();
        let (server, rx) = server(dir.path());
        let mut paths = vec![doc(dir.path(), "a.md"), odd];
        let launched = launch(dir.path(), &mut paths, false, &mut |_| {});
        assert!(matches!(launched, Launch::Window(None)));
        assert!(rx.try_recv().is_err());
        server.close();
    }
}
