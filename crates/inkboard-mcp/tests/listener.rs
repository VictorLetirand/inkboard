//! The serving side of live mode as a server uses it, guarded against the other accounts of the machine. Nothing leaves the
//! loopback interface and no test measures a duration: the long timeouts only keep a broken test from hanging.

use inkboard_mcp::live::{Guard, Listener, Reply, Settings, read_info, touches_local_files};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

const TOKEN: &str = "1111111111111111111111111111111111111111111111111111111111111111";
const HANG: Duration = Duration::from_secs(20);

struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("inkboard-listener-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn nap(_: Duration) {}

fn guard() -> Guard {
    Guard { max_waiting: 8, request_within: HANG, free_wrong_tokens: 3, penalty: Duration::from_secs(1), max_penalized: 8, pause: nap }
}

fn settings(guard: Guard) -> Settings {
    Settings { answer_within: HANG, not_run: "not run", still_running: "still running", closing: "closing", guard: Some(guard) }
}

fn start(dir: &Dir, settings: Settings) -> (Listener, u16) {
    let file = dir.0.join("x.live.json");
    let listener = Listener::start(file.clone(), TOKEN.to_owned(), settings, || {}).unwrap();
    (listener, read_info(&file).unwrap().port)
}

fn connect(port: u16) -> TcpStream {
    let s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(HANG)).unwrap();
    s
}

fn answer(s: TcpStream) -> Value {
    let mut line = String::new();
    BufReader::new(s).read_line(&mut line).unwrap();
    serde_json::from_str(&line).unwrap_or(Value::Null)
}

fn ask(port: u16, token: &str) -> Value {
    let mut s = connect(port);
    writeln!(s, "{}", json!({"token": token, "tool": "describe_board", "args": {}})).unwrap();
    answer(s)
}

/// The connection was closed without anything being said.
fn closed(mut s: TcpStream) -> bool {
    // shorter than the 10 seconds an unguarded listener gives each read
    s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let mut one = [0u8; 1];
    match s.read(&mut one) {
        Ok(n) => n == 0,
        Err(e) => !matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut),
    }
}

/// Waits for the next request.
fn next(listener: &Listener) -> inkboard_mcp::live::Request {
    for _ in 0..20_000 {
        if let Some(r) = listener.try_recv() {
            return r;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    panic!("no request");
}

#[test]
fn wrong_tokens_are_refused_counted_and_slowed_after_three() {
    static PAUSES: AtomicUsize = AtomicUsize::new(0);
    fn count(_: Duration) {
        PAUSES.fetch_add(1, Ordering::SeqCst);
    }
    let dir = Dir::new("penalty");
    let (listener, port) = start(&dir, settings(Guard { pause: count, ..guard() }));
    for n in 1..=5 {
        let r = ask(port, "wrong");
        assert_eq!((r["ok"].clone(), r["error"].clone()), (json!(false), json!("token refused")), "{n}");
        assert_eq!(PAUSES.load(Ordering::SeqCst), n.max(3) - 3, "{n}");
    }
    assert_eq!(listener.refused(), 5);
    assert!(listener.try_recv().is_none(), "nothing reaches the board");
}

#[test]
fn a_connection_that_says_nothing_cannot_keep_the_others_out() {
    let dir = Dir::new("waiting");
    let (listener, port) = start(&dir, settings(Guard { max_waiting: 2, ..guard() }));
    let (first, second, third) = (connect(port), connect(port), connect(port));
    assert!(closed(first), "the oldest silent connection makes room");
    let asking = std::thread::spawn(move || ask(port, TOKEN));
    let request = next(&listener);
    assert!(request.claim());
    request.answer(Reply::Ok(json!({"seen": true})));
    assert_eq!(asking.join().unwrap()["result"]["seen"], true);
    drop((second, third));
}

#[test]
fn a_request_must_arrive_in_time_and_within_16_mib() {
    let dir = Dir::new("bounds");
    let (_listener, port) = start(&dir, settings(Guard { request_within: Duration::ZERO, ..guard() }));
    let mut slow = connect(port);
    slow.write_all(b"{\"token\":").unwrap();
    assert!(closed(slow), "half a request is not waited for");

    let (listener, port) = start(&dir, settings(guard()));
    let mut big = connect(port);
    big.write_all(&vec![b'a'; 16 << 20]).unwrap();
    assert_eq!(answer(big)["error"], "invalid request");
    assert!(listener.try_recv().is_none());
}

#[test]
fn a_request_given_up_on_is_not_run_later() {
    let dir = Dir::new("busy");
    let (listener, port) = start(&dir, Settings { answer_within: Duration::ZERO, ..settings(guard()) });
    assert_eq!(ask(port, TOKEN)["error"], "not run");
    assert!(!next(&listener).claim(), "its sender was told it did not run");
}

#[cfg(unix)]
#[test]
fn the_discovery_file_is_private_and_a_link_there_is_not_followed() {
    use std::os::unix::fs::PermissionsExt;
    let dir = Dir::new("private");
    let file = dir.0.join("x.live.json");
    let elsewhere = dir.0.join("elsewhere");
    std::fs::write(&elsewhere, "theirs").unwrap();
    std::os::unix::fs::symlink(&elsewhere, &file).unwrap();
    let (_listener, _) = start(&dir, settings(guard()));
    assert_eq!(std::fs::read_to_string(&elsewhere).unwrap(), "theirs");
    assert_eq!(std::fs::symlink_metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
}

#[test]
fn debug_never_shows_a_token() {
    let dir = Dir::new("debug");
    let (listener, _) = start(&dir, settings(guard()));
    let info = read_info(&dir.0.join("x.live.json")).unwrap();
    for shown in [format!("{listener:?}"), format!("{info:?}")] {
        assert!(!shown.contains(TOKEN), "{shown}");
    }
}

#[test]
fn local_files_are_seen_inside_a_batch_whatever_the_tool_is_called() {
    for tool in ["add_image", "inkboard_add_image"] {
        let args = json!({"operations": [{"tool": tool, "args": {"data_base64": "aGk="}}]});
        assert!(touches_local_files("batch", &args), "{tool}");
    }
}
