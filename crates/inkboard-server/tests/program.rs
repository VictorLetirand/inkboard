//! The program itself, run as another process. These tests are apart from the others, and take turns, because of how a process is
//! started on Unix: until it execs, the child holds a copy of every file the parent has open, locks included, so a lock released
//! meanwhile by a test running beside is still held for a moment. The server never starts a process, so it is not concerned.
//! Every call stops before the network is opened.

use inkboard_core::model::Document;
use inkboard_core::restore;
use inkboard_core::serial;
use inkboard_host::{DEFAULT_WEB_PAGE, HostAddress};
use inkboard_server::agent::{board_discovery, folder_discovery};
use inkboard_server::folder::{DEFAULT_MAX_BOARDS, Folder, FolderOptions, FolderServer, WallClock};
use inkboard_server::state::{BoardState, State, beside, lock};
use inkboard_session::sim::{NetConfig, SimNet};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

/// Held by each test of this file from start to end: they take locks and start processes.
fn one_at_a_time() -> MutexGuard<'static, ()> {
    static TURN: Mutex<()> = Mutex::new(());
    TURN.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A folder of its own for one test, removed at the end.
struct Dir(PathBuf);

impl Dir {
    fn board(&self, id: &str) -> PathBuf {
        self.0.join(format!("{id}.inkboard"))
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn with_boards(name: &str, ids: &[&str]) -> Dir {
    let dir = Dir(std::env::temp_dir().join(format!("inkboard-program-{}-{name}", std::process::id())));
    let _ = std::fs::remove_dir_all(&dir.0);
    std::fs::create_dir_all(&dir.0).unwrap();
    for id in ids {
        serial::save(&Document::new(id), &dir.board(id)).unwrap();
    }
    dir
}

/// Serves the folder once, on the simulated network, so that its boards have their state files.
fn serve_once(dir: &Dir) {
    let options = FolderOptions {
        name: "Server".to_owned(),
        max_guests: 3,
        max_boards: DEFAULT_MAX_BOARDS,
        address: HostAddress { host: "host".to_owned(), relays: Vec::new() },
        web_page: DEFAULT_WEB_PAGE.to_owned(),
        wall: WallClock::system(),
        entropy_seed: Some(11),
    };
    let listener = Box::new(SimNet::new(3, NetConfig::ideal()).transport("host"));
    let (server, _) = FolderServer::start(Folder::open(&dir.0).unwrap(), options, listener, 0).unwrap();
    server.shutdown(0).1.unwrap();
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap()
}

/// The 64-digit values of a state file.
fn secrets(text: &str) -> Vec<&str> {
    text.split('"').filter(|part| part.len() == 64).collect()
}

/// Runs the program and returns what it said on its error output; it must fail. Every call here stops before the network is opened:
/// the relay given last is not one, should the check under test let it through.
fn refused(args: &[&std::ffi::OsStr]) -> String {
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_inkboard-server")).arg("serve").args(args).args(["--relay", "not-a-url"]).output().unwrap();
    assert!(!out.status.success(), "{args:?}");
    assert!(out.stdout.is_empty(), "{args:?}: no link is printed");
    String::from_utf8_lossy(&out.stderr).into_owned()
}

/// [`refused`], with the settings of a bucket taken out of the environment.
fn refused_without_s3(args: &[&str]) -> String {
    let dir = with_boards("mirror-refused", &["plan"]);
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_inkboard-server"))
        .arg("serve")
        .arg(&dir.0)
        .args(args)
        .args(["--relay", "not-a-url"])
        .env_remove("INKBOARD_S3_ENDPOINT")
        .env_remove("INKBOARD_S3_ACCESS_KEY_ID")
        .env_remove("INKBOARD_S3_SECRET_ACCESS_KEY")
        .env_remove("AWS_ACCESS_KEY_ID")
        .env_remove("AWS_SECRET_ACCESS_KEY")
        .output()
        .unwrap();
    assert!(!out.status.success(), "{args:?}");
    String::from_utf8_lossy(&out.stderr).into_owned()
}

#[test]
fn a_mirror_that_cannot_be_used_stops_the_start_and_says_why() {
    let _turn = one_at_a_time();
    assert!(refused_without_s3(&["--mirror", "s3://"]).contains("bucket is missing"));
    assert!(refused_without_s3(&["--mirror", "s3://bucket/boards"]).contains("--s3-endpoint"));
    let plain = refused_without_s3(&["--mirror", "s3://bucket/boards", "--s3-endpoint", "http://example.org"]);
    assert!(plain.contains("https://"), "{plain}");
    let keys = refused_without_s3(&["--mirror", "s3://bucket/boards", "--s3-endpoint", "https://example.org"]);
    assert!(keys.contains("access key is missing"), "{keys}");
    assert!(refused_without_s3(&["--mirror", "ftp://somewhere"]).contains("folder or an s3://"));
    assert!(refused_without_s3(&["--mirror", "no-such-folder-here"]).contains("cannot open the mirror"));
}

macro_rules! refused {
    ($($arg:expr),*) => {
        refused(&[$(AsRef::<std::ffi::OsStr>::as_ref(&$arg)),*])
    };
}

#[test]
fn the_program_serves_a_folder_given_a_folder_and_renews_the_links_asked() {
    let _turn = one_at_a_time();
    let dir = with_boards("program", &["plan", "other"]);
    serve_once(&dir);
    let state = |id: &str| read(&beside(&dir.board(id), ".serve"));
    let (plan, other) = (state("plan"), state("other"));

    assert!(refused!(dir.0, "--create").contains("--create is for one board"));
    assert!(refused!(dir.0, "--new-links").contains("say whose links"));
    assert!(refused!(dir.0, "--new-links", "plan", "--all").contains("not both"));
    assert!(refused!(dir.0, "--new-links", "nope").contains("no new links for \"nope\""));
    assert!(refused!(dir.0, "--all").contains("--new-links"));
    assert_eq!((state("plan"), state("other")), (plan.clone(), other.clone()));

    // a revocation holds even when the start fails afterwards
    let said = refused!(dir.0, "--new-links", "plan");
    assert!(said.contains("not-a-url"), "{said}");
    assert!(state("plan") != plan && state("other") == other, "{said}");
    assert!(secrets(&state("plan")).iter().all(|s| !said.contains(s)));
    let plan = state("plan");
    refused!("--new-links", "--all", dir.0);
    assert!(state("plan") != plan && state("other") != other);

    let held = Folder::open(&dir.0).unwrap();
    assert!(refused!(dir.0).contains("already serving"));
    drop(held);
}

#[test]
fn the_program_keeps_serving_one_board_as_before() {
    let _turn = one_at_a_time();
    let dir = with_boards("program-file", &["plan"]);
    let board = dir.board("plan");
    let serve = beside(&board, ".serve");

    for wrong in [["--max-boards", "3"], ["--new-links", "--all"]] {
        assert!(refused!(board, wrong[0], wrong[1]).contains("are for a folder"), "{wrong:?}");
    }
    assert!(refused!(board, "--new-links", "plan").contains("takes no value"));
    assert!(!serve.exists());

    State::fresh().unwrap().save(&serve).unwrap();
    let before = read(&serve);
    // the option followed by the board, as it could be written before folders
    assert!(refused!("--new-links", board).contains("not-a-url"));
    let after = read(&serve);
    assert_ne!(after, before);
    assert!(refused!(board, "--new-links").contains("not-a-url"));
    assert_ne!(read(&serve), after);

    BoardState::fresh("plan").unwrap().save(&serve).unwrap();
    let folded = read(&serve);
    assert!(refused!(board, "--new-links").contains("served folder"));
    assert_eq!(read(&serve), folded);

    let held = lock(&board).unwrap();
    assert!(refused!(board).contains("already serving"));
    drop(held);
}

#[test]
fn a_second_server_is_refused_before_it_touches_the_agents_discovery_file() {
    let _turn = one_at_a_time();
    let dir = with_boards("program-agent", &["plan"]);
    let (in_folder, beside_board) = (folder_discovery(&dir.0), board_discovery(&dir.board("plan")));
    std::fs::write(&in_folder, "the running server's").unwrap();
    std::fs::write(&beside_board, "the running server's").unwrap();

    let held = Folder::open(&dir.0).unwrap();
    assert!(refused!(dir.0, "--agent").contains("already serving"));
    drop(held);
    let held = lock(&dir.board("plan")).unwrap();
    assert!(refused!(dir.board("plan"), "--agent").contains("already serving"));
    drop(held);
    assert_eq!((read(&in_folder), read(&beside_board)), ("the running server's".to_owned(), "the running server's".to_owned()));
}

#[test]
fn the_program_lists_restore_points_and_puts_one_back() {
    let _turn = one_at_a_time();
    let dir = with_boards("program-restore", &["plan"]);
    let board = dir.board("plan");
    let run = |args: &[&str]| {
        let out = std::process::Command::new(env!("CARGO_BIN_EXE_inkboard-server")).arg("restore").arg(&board).args(args).output().unwrap();
        (out.status.success(), String::from_utf8_lossy(&out.stdout).into_owned(), String::from_utf8_lossy(&out.stderr).into_owned())
    };
    let (ok, said, _) = run(&[]);
    assert!(ok && said.contains("no restore point"), "{said}");

    let root = dir.0.join(".inkboard-server/restore");
    let point = restore::create(&root, &restore::board_key(Some(&board)), &Document::new("earlier"), restore::Kind::Auto, 1_800_000_000).unwrap();
    let name = point.path.file_name().unwrap().to_str().unwrap().to_owned();
    let (ok, said, _) = run(&[]);
    assert!(ok && said.contains(&name) && said.contains("2027-01-15 08:00:00 UTC"), "{said}");
    assert!(!said.contains("earlier"), "nothing of the board is shown: {said}");

    let held = lock(&board).unwrap();
    let (ok, _, why) = run(&[&name]);
    assert!(!ok && why.contains("already serving"), "{why}");
    drop(held);
    let (ok, said, why) = run(&[&name]);
    assert!(ok, "{said} {why}");
    assert_eq!(serial::load(&board).unwrap().name, "earlier");
}

#[test]
fn the_program_refuses_a_home_page_it_cannot_protect_and_writes_nothing() {
    let _turn = one_at_a_time();
    let dir = with_boards("program-http", &["plan"]);
    let files = || {
        let mut names: Vec<_> = std::fs::read_dir(&dir.0).unwrap().map(|e| e.unwrap().file_name()).collect();
        names.sort();
        names
    };
    let before = files();
    // outside the served folder
    let secret = |name: &str, content: &str| {
        let path = std::env::temp_dir().join(format!("inkboard-program-{}-{name}", std::process::id()));
        std::fs::write(&path, content).unwrap();
        path
    };
    let good = secret("password", "correct horse battery\n");
    let short = secret("short", "elevenchars\n");
    let taken = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let taken_addr = taken.local_addr().unwrap().to_string();
    let any = "127.0.0.1:0";

    let without = std::process::Command::new(env!("CARGO_BIN_EXE_inkboard-server"))
        .arg("serve")
        .arg(&dir.0)
        .args(["--http", any, "--relay", "not-a-url"])
        .env_remove("INKBOARD_PASSWORD")
        .output()
        .unwrap();
    assert!(!without.status.success() && String::from_utf8_lossy(&without.stderr).contains("needs a password"));
    assert!(refused!(dir.0, "--http", any, "--password-file", short).contains("12 characters"));
    assert!(refused!(dir.0, "--http", "0.0.0.0:0", "--password-file", good).contains("--plain-http"));
    assert!(refused!(dir.0, "--http", taken_addr, "--password-file", good).contains("cannot listen"));
    assert!(refused!(dir.0, "--http", any, "--password-file", good, "--public-url", "http://boards.example").contains("https"));
    // a refused start renews nothing either
    assert!(refused!(dir.0, "--new-links", "plan", "--http", any, "--password-file", short).contains("12 characters"));
    assert!(refused!(dir.board("plan"), "--http", any, "--password-file", good).contains("--http is for a folder"));
    let missing = dir.0.join("no-client");
    assert!(refused!(dir.0, "--http", any, "--password-file", good, "--web-dir", missing).contains("web client"));
    // a client folder from which the secrets could be downloaded
    let outside = Dir(std::env::temp_dir().join(format!("inkboard-program-{}-open", std::process::id())));
    let _ = std::fs::remove_dir_all(&outside.0);
    std::fs::create_dir_all(outside.0.join("boards")).unwrap();
    std::fs::write(outside.0.join("index.html"), "client").unwrap();
    std::fs::write(outside.0.join("inkboard-version.txt"), env!("CARGO_PKG_VERSION")).unwrap();
    std::fs::write(outside.0.join("password"), "correct horse battery").unwrap();
    let inside = outside.0.join("password");
    assert!(refused!(dir.0, "--http", any, "--password-file", inside, "--web-dir", outside.0).contains("everybody could download"));
    assert!(refused!(outside.0.join("boards"), "--http", any, "--password-file", good, "--web-dir", outside.0).contains("everybody could download"));
    for alone in [["--web-dir", "x"], ["--password-file", "x"], ["--public-url", "https://x"], ["--allow-host", "x"], ["--max-import-mb", "3"]] {
        assert!(refused!(dir.0, alone[0], alone[1]).contains("--http"), "{alone:?}");
    }
    assert!(refused!(dir.0, "--plain-http").contains("--http"));
    assert_eq!(files(), before);

    // accepted: it goes on to the network
    let said = refused!(dir.0, "--http", any, "--password-file", good);
    assert!(said.contains("not-a-url") && !said.contains("horse"), "{said}");
    for file in [good, short] {
        let _ = std::fs::remove_file(file);
    }
}

#[test]
fn the_program_makes_a_token_and_refuses_to_open_the_remote_agent_without_a_good_one() {
    let _turn = one_at_a_time();
    let made = |n: u8| {
        let out = std::process::Command::new(env!("CARGO_BIN_EXE_inkboard-server")).arg("mcp-token").output().unwrap();
        assert!(out.status.success() && out.stderr.is_empty(), "{n}");
        String::from_utf8(out.stdout).unwrap()
    };
    let (first, second) = (made(1), made(2));
    let (first, second) = (first.trim_end(), second.trim_end());
    assert_eq!(first.len(), 64, "32 bytes as text: {first}");
    assert!(first.bytes().all(|b| b.is_ascii_hexdigit()));
    assert_ne!(first, second, "a new one each time");

    let dir = with_boards("program-mcp", &["plan"]);
    let files = || {
        let mut names: Vec<_> = std::fs::read_dir(&dir.0).unwrap().map(|e| e.unwrap().file_name()).collect();
        names.sort();
        names
    };
    let before = files();
    let file = |name: &str, content: &str| {
        let path = std::env::temp_dir().join(format!("inkboard-program-{}-{name}", std::process::id()));
        std::fs::write(&path, content).unwrap();
        path
    };
    let password = file("mcp-password", "correct horse battery\n");
    let good = file("mcp-token", &format!("{first}\n"));
    let short = file("mcp-short", "0123456789abcdef0123456789abcde\n");
    let same = file("mcp-same", "correct horse battery and more characters\n");
    let any = "127.0.0.1:0";
    let base = |extra: &[&std::ffi::OsStr]| {
        let mut args: Vec<&std::ffi::OsStr> = vec![dir.0.as_ref(), "--http".as_ref(), any.as_ref(), "--password-file".as_ref(), password.as_ref()];
        args.extend_from_slice(extra);
        refused(&args)
    };
    assert!(base(&["--mcp-http".as_ref()]).contains("--mcp-token-file"), "no token file");
    assert!(base(&["--mcp-http".as_ref(), "--mcp-token-file".as_ref(), short.as_ref()]).contains("32 characters"));
    let missing = dir.0.join("no-token");
    assert!(base(&["--mcp-http".as_ref(), "--mcp-token-file".as_ref(), missing.as_ref()]).contains("cannot read the token file"));
    // the same password in both files: refused
    let equal_password = file("mcp-equal-password", &format!("{}\n", "x".repeat(40)));
    let equal_token = file("mcp-equal-token", &format!("{}\n", "x".repeat(40)));
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_inkboard-server"))
        .arg("serve")
        .arg(&dir.0)
        .args(["--http", any, "--relay", "not-a-url", "--mcp-http", "--password-file"])
        .arg(&equal_password)
        .arg("--mcp-token-file")
        .arg(&equal_token)
        .output()
        .unwrap();
    assert!(!out.status.success());
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(said.contains("must not be the password") && !said.contains(&"x".repeat(40)), "{said}");
    // beyond this machine: the rules of the page
    let beyond = std::process::Command::new(env!("CARGO_BIN_EXE_inkboard-server"))
        .arg("serve")
        .arg(&dir.0)
        .args(["--http", "0.0.0.0:0", "--relay", "not-a-url", "--mcp-http", "--mcp-token-file"])
        .arg(&good)
        .arg("--password-file")
        .arg(&password)
        .output()
        .unwrap();
    assert!(!beyond.status.success() && String::from_utf8_lossy(&beyond.stderr).contains("--plain-http"));
    // the options of the agent need the page, and each other
    for alone in [["--mcp-http", ""], ["--mcp-read-only", ""], ["--mcp-token-file", "x"]] {
        let args: Vec<&std::ffi::OsStr> =
            if alone[1].is_empty() { vec![dir.0.as_ref(), alone[0].as_ref()] } else { vec![dir.0.as_ref(), alone[0].as_ref(), alone[1].as_ref()] };
        assert!(refused(&args).contains("--http") || refused(&args).contains("--mcp-http"), "{alone:?}");
    }
    assert!(base(&["--mcp-token-file".as_ref(), good.as_ref()]).contains("--mcp-http"));
    assert!(base(&["--mcp-read-only".as_ref()]).contains("--mcp-http"));
    assert_eq!(files(), before, "a refused start wrote nothing");
    // accepted: it goes on to the network
    let said = base(&["--mcp-http".as_ref(), "--mcp-token-file".as_ref(), good.as_ref(), "--mcp-read-only".as_ref()]);
    assert!(said.contains("not-a-url") && !said.contains(first), "{said}");
    for path in [password, good, short, same, equal_password, equal_token] {
        let _ = std::fs::remove_file(path);
    }
}
