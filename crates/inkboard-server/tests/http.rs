//! The home page over loopback: the boards are served on the simulated network, the page's clock is virtual, and each request is sent
//! from another thread while this one turns the loop of the boards, as the program does.

use inkboard_core::model::Document;
use inkboard_core::serial;
use inkboard_host::{DEFAULT_WEB_PAGE, HostAddress};
use inkboard_server::auth::{Password, Rules, SESSION_IDLE_MS};
use inkboard_server::folder::{DEFAULT_MAX_BOARDS, Folder, FolderOptions, FolderServer, WallClock};
use inkboard_server::http::{self, Calls, Clock, Page, Settings, Timing};
use inkboard_server::state::{BoardState, beside};
use inkboard_server::web::{VERSION_FILE, WebDir};
use inkboard_session::crypto::{FrameCipher, SecureChannel, SeededEntropy, Side, Ticket, join_proof};
use inkboard_session::proto::Role;
use inkboard_session::sim::{NetConfig, SimConn, SimNet};
use inkboard_session::transport::{Connection, Transport};
use inkboard_session::{Client, ClientConfig, JsonCodec};
use std::fmt::Write as _;
use std::future::Future;
use std::io::{Read as _, Write as _};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const PASSWORD: &str = "correct horse battery";
const HOST_ID: &str = "host";

struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("inkboard-http-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
    fn board(&self, id: &str) -> PathBuf {
        self.0.join(format!("{id}.inkboard"))
    }
    /// Every file name of the folder, and the content of the board files.
    fn snapshot(&self) -> Vec<(String, Vec<u8>)> {
        let mut found: Vec<(String, Vec<u8>)> = std::fs::read_dir(&self.0)
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p.is_file())
            .map(|p| {
                let name = p.file_name().unwrap().to_string_lossy().into_owned();
                let content = if p.extension().is_some_and(|e| e == "inkboard" || e == "serve") { std::fs::read(&p).unwrap() } else { Vec::new() };
                (name, content)
            })
            .collect();
        found.sort();
        found
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[derive(Default)]
struct TestClock {
    now: AtomicU64,
    waits: Mutex<Vec<u64>>,
}

impl TestClock {
    fn pass(&self, ms: u64) {
        self.now.fetch_add(ms, Ordering::SeqCst);
    }
}

impl Clock for TestClock {
    fn now(&self) -> u64 {
        self.now.load(Ordering::SeqCst)
    }
    fn wait(&self, ms: u64) -> Pin<Box<dyn Future<Output = ()> + Send>> {
        self.waits.lock().unwrap().push(ms);
        self.pass(ms);
        Box::pin(std::future::ready(()))
    }
}

struct Reply {
    status: u16,
    head: String,
    body: String,
}

impl Reply {
    fn header(&self, name: &str) -> Option<&str> {
        self.head.lines().filter_map(|l| l.split_once(':')).find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| v.trim())
    }

    fn parse(bytes: &[u8]) -> Self {
        let text = String::from_utf8_lossy(bytes).into_owned();
        let (head, body) = text.split_once("\r\n\r\n").unwrap_or((&text, ""));
        let status = head.split(' ').nth(1).and_then(|s| s.parse().ok()).unwrap_or(0);
        Self { status, head: head.to_owned(), body: body.to_owned() }
    }
}

/// Sends bytes and reads all that comes back; a connection closed by the server ends it, however it was closed.
fn exchange(addr: SocketAddr, bytes: &[u8]) -> Vec<u8> {
    let mut stream = TcpStream::connect(addr).unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
    let _ = stream.write_all(bytes);
    let mut out = Vec::new();
    let _ = stream.read_to_end(&mut out);
    out
}

struct Site {
    dir: Dir,
    server: FolderServer,
    calls: Calls,
    _page: Page,
    net: SimNet,
    addr: SocketAddr,
    clock: Arc<TestClock>,
    log: Arc<Mutex<Vec<String>>>,
}

/// A logged-in browser.
#[derive(Clone)]
struct Login {
    cookie: String,
    csrf: String,
}

fn between<'a>(text: &'a str, start: &str, end: &str) -> &'a str {
    let from = text.find(start).unwrap_or_else(|| panic!("no {start:?} in {text}")) + start.len();
    &text[from..from + text[from..].find(end).unwrap()]
}

fn encoded(value: &str) -> String {
    value.bytes().map(|b| if b.is_ascii_alphanumeric() { char::from(b).to_string() } else { format!("%{b:02X}") }).collect()
}

fn form(fields: &[(&str, &str)]) -> String {
    fields.iter().map(|(n, v)| format!("{n}={}", encoded(v))).collect::<Vec<_>>().join("&")
}

impl Site {
    fn start(name: &str, boards: &[&str]) -> Self {
        Self::with(name, boards, |_| {})
    }

    fn with(name: &str, boards: &[&str], change: impl FnOnce(&mut Settings)) -> Self {
        let dir = Dir::new(name);
        for id in boards {
            serial::save(&Document::new(id), &dir.board(id)).unwrap();
        }
        let net = SimNet::new(3, NetConfig::ideal());
        let options = FolderOptions {
            name: "Server".to_owned(),
            max_guests: 3,
            max_boards: DEFAULT_MAX_BOARDS,
            address: HostAddress { host: HOST_ID.to_owned(), relays: Vec::new() },
            web_page: DEFAULT_WEB_PAGE.to_owned(),
            wall: WallClock::system(),
            entropy_seed: Some(11),
        };
        let (server, _) = FolderServer::start(Folder::open(&dir.0).unwrap(), options, Box::new(net.transport(HOST_ID)), net.now()).unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let clock = Arc::new(TestClock::default());
        let log = Arc::new(Mutex::new(Vec::new()));
        let said = log.clone();
        let mut settings = Settings {
            password: Password::new(PASSWORD).unwrap(),
            rules: Rules::new(addr, None, &[]).unwrap(),
            web: None,
            max_import: 1 << 20,
            plain_warning: false,
            timing: Timing::default(),
            clock: clock.clone(),
            log: Arc::new(move |line: &str| said.lock().unwrap().push(line.to_owned())),
            mcp: None,
            read_import: None,
        };
        change(&mut settings);
        let (page, calls) = http::start(listener, settings).unwrap();
        Self { dir, server, calls, _page: page, net, addr, clock, log }
    }

    fn turn(&mut self) {
        let lines = self.calls.serve(&mut self.server);
        self.log.lock().unwrap().extend(lines);
        self.net.advance(10);
        let lines = self.server.step(self.net.now());
        self.log.lock().unwrap().extend(lines);
    }

    /// The loop of the boards turns while `work` runs on another thread.
    fn during<T: Send + 'static>(&mut self, work: impl FnOnce() -> T + Send + 'static) -> T {
        let thread = std::thread::spawn(work);
        while !thread.is_finished() {
            self.turn();
            std::thread::sleep(Duration::from_millis(1));
        }
        thread.join().unwrap()
    }

    fn send(&mut self, bytes: Vec<u8>) -> Reply {
        let addr = self.addr;
        Reply::parse(&self.during(move || exchange(addr, &bytes)))
    }

    fn host(&self) -> String {
        self.addr.to_string()
    }

    fn origin(&self) -> String {
        format!("http://{}", self.addr)
    }

    fn request(&mut self, method: &str, path: &str, headers: &[(&str, &str)], body: &[u8]) -> Reply {
        let mut head = format!("{method} {path} HTTP/1.1\r\n");
        if !headers.iter().any(|(n, _)| n.eq_ignore_ascii_case("host")) {
            let _ = write!(head, "Host: {}\r\n", self.host());
        }
        for (name, value) in headers {
            let _ = write!(head, "{name}: {value}\r\n");
        }
        if method == "POST" && !headers.iter().any(|(n, _)| n.eq_ignore_ascii_case("content-length")) {
            let _ = write!(head, "Content-Length: {}\r\n", body.len());
        }
        let mut bytes = (head + "\r\n").into_bytes();
        bytes.extend_from_slice(body);
        self.send(bytes)
    }

    fn get(&mut self, path: &str, login: Option<&Login>) -> Reply {
        match login {
            Some(login) => self.request("GET", path, &[("Cookie", &login.cookie)], b""),
            None => self.request("GET", path, &[], b""),
        }
    }

    fn try_password(&mut self, password: &str) -> Reply {
        let origin = self.origin();
        self.request(
            "POST",
            "/login",
            &[("Origin", &origin), ("Content-Type", "application/x-www-form-urlencoded")],
            form(&[("password", password)]).as_bytes(),
        )
    }

    fn login(&mut self) -> Login {
        let reply = self.try_password(PASSWORD);
        assert_eq!(reply.status, 303, "{}", reply.body);
        let cookie = reply.header("set-cookie").unwrap().split(';').next().unwrap().to_owned();
        let page = self.request("GET", "/", &[("Cookie", &cookie)], b"");
        let csrf = between(&page.body, "name=\"csrf\" value=\"", "\"").to_owned();
        Login { cookie, csrf }
    }

    /// A form of the page, sent as a browser would: with the cookie, the origin and the CSRF token.
    fn post(&mut self, path: &str, login: &Login, fields: &[(&str, &str)]) -> Reply {
        let origin = self.origin();
        let mut all = vec![("csrf", login.csrf.as_str())];
        all.extend_from_slice(fields);
        let headers = [("Cookie", login.cookie.as_str()), ("Origin", &origin), ("Content-Type", "application/x-www-form-urlencoded")];
        self.request("POST", path, &headers, form(&all).as_bytes())
    }

    fn import(&mut self, login: &Login, name: &str, bytes: &[u8]) -> Reply {
        let origin = self.origin();
        let name = encoded(name);
        let headers = [("Cookie", login.cookie.as_str()), ("Origin", &origin), ("X-CSRF-Token", &login.csrf), ("X-Board-Name", &name)];
        self.request("POST", "/import", &headers, bytes)
    }

    fn state(&self, id: &str) -> BoardState {
        BoardState::load(&beside(&self.dir.board(id), ".serve"), id).unwrap().unwrap()
    }

    fn ticket(&self, id: &str, role: Role) -> Ticket {
        self.state(id).keys.ticket(role, HOST_ID, &[]).unwrap()
    }

    /// Whether a guest holding `ticket` is let in.
    fn welcomed(&mut self, name: &str, ticket: &Ticket) -> bool {
        let cfg = ClientConfig::new(name, ticket.role, join_proof(&ticket.key, name, ticket.role));
        let mut chan = SecureChannel::new(FrameCipher::new(&ticket.key, Side::Guest), Box::new(JsonCodec), Box::new(SeededEntropy::new(5)), 1 << 22);
        let mut conn: SimConn = self.net.transport(name).connect(HOST_ID).unwrap();
        let mut client = Client::new(cfg);
        client.connect(self.net.now());
        for _ in 0..50 {
            self.turn();
            while let Some(frame) = conn.recv() {
                if let Ok(message) = chan.open(&frame) {
                    let _ = client.handle(message, self.net.now());
                }
            }
            client.tick(self.net.now());
            for message in client.take_outbox() {
                if let Ok(frame) = chan.seal(&message) {
                    let _ = conn.send(&frame);
                }
            }
        }
        let guests = |s: &Self| s.server.boards().iter().map(|b| b.guests).sum::<usize>();
        let welcomed = guests(self) > 0;
        conn.close();
        client.connection_lost();
        for _ in 0..50 {
            self.turn();
        }
        welcomed
    }

    fn said(&self) -> String {
        self.log.lock().unwrap().join("\n")
    }
}

fn board_bytes(name: &str) -> Vec<u8> {
    serial::to_json(&Document::new(name), false).into_bytes()
}

/* ------------------------------------------------------------------------------------------------------------------- access */

#[test]
fn without_a_session_nothing_is_shown_and_nothing_is_done() {
    let mut site = Site::start("nobody", &["private-plan"]);
    let before = site.dir.snapshot();
    let home = site.get("/", None);
    assert_eq!(home.status, 200);
    assert!(home.body.contains("type=\"password\"") && !home.body.contains("private-plan"), "{}", home.body);
    let origin = site.origin();
    for cookie in ["", "inkboard_session=", "inkboard_session=0000000000000000000000000000000000000000000000000000000000000000"] {
        for path in ["/links", "/create", "/renew", "/logout"] {
            let headers = [("Origin", origin.as_str()), ("Cookie", cookie), ("Content-Type", "application/x-www-form-urlencoded")];
            let reply = site.request("POST", path, &headers, b"id=private-plan&confirm=yes&csrf=x");
            assert_eq!(reply.status, 401, "{path} {cookie}");
            assert!(!reply.body.contains("inkboard://"), "{}", reply.body);
        }
        // refused before the body is read
        let reply = site.request("POST", "/import", &[("Origin", &origin), ("Cookie", cookie), ("Content-Length", "1000000")], b"");
        assert_eq!(reply.status, 401);
    }
    assert_eq!(site.dir.snapshot(), before);
}

#[test]
fn a_wrong_password_says_nothing_and_the_right_one_opens_a_session() {
    let mut site = Site::start("login", &["plan"]);
    let wrong: Vec<Reply> = ["", "a", "correct horse batterx"].iter().map(|p| site.try_password(p)).collect();
    for reply in &wrong {
        assert_eq!((reply.status, &reply.body), (401, &wrong[0].body));
        assert!(reply.header("set-cookie").is_none());
    }
    let reply = site.try_password(PASSWORD);
    assert_eq!((reply.status, reply.header("location")), (303, Some("/")));
    let cookie = reply.header("set-cookie").unwrap();
    assert!(cookie.starts_with("inkboard_session=") && cookie.ends_with("; HttpOnly; SameSite=Strict; Path=/"), "{cookie}");
    let login = site.login();
    assert!(site.get("/", Some(&login)).body.contains("<bdi>plan</bdi>"));
    // logged out, the cookie opens nothing
    let out = site.post("/logout", &login, &[]);
    assert_eq!(out.status, 303);
    assert!(out.header("set-cookie").unwrap().ends_with("Max-Age=0"));
    assert_eq!(site.post("/links", &login, &[("id", "plan")]).status, 401);
}

#[test]
fn a_session_left_for_eight_hours_is_over() {
    let mut site = Site::start("idle", &["plan"]);
    let login = site.login();
    site.clock.pass(SESSION_IDLE_MS);
    assert_eq!(site.post("/links", &login, &[("id", "plan")]).status, 401);
    assert!(site.get("/", Some(&login)).body.contains("type=\"password\""));
}

#[test]
fn twenty_failures_close_the_login_for_five_minutes_and_not_the_boards() {
    let mut site = Site::start("flood", &["plan"]);
    for n in 0..20 {
        assert_eq!(site.try_password("not the password").status, 401, "try {n}");
    }
    // one second each after the first five
    assert_eq!(*site.clock.waits.lock().unwrap(), vec![1_000; 15]);
    for password in ["not the password", PASSWORD] {
        let reply = site.try_password(password);
        assert_eq!(reply.status, 429);
        assert_eq!(reply.header("retry-after"), Some("300"));
        assert!(reply.header("set-cookie").is_none());
    }
    let ticket = site.ticket("plan", Role::Edit);
    assert!(site.welcomed("a guest", &ticket), "guest links still open");
    let said = site.said();
    assert_eq!(said.matches("login refused").count(), 20, "{said}");
    assert_eq!(said.matches("every try is refused").count(), 1, "{said}");
    site.clock.pass(5 * 60_000);
    assert_eq!(site.try_password(PASSWORD).status, 303);
}

#[test]
fn another_site_cannot_act_for_the_owner() {
    let mut site = Site::start("csrf", &["plan"]);
    let login = site.login();
    let other = site.login();
    let before = site.dir.snapshot();
    let origin = site.origin();
    let port = site.addr.port();
    let elsewhere = format!("http://localhost:{port}");
    for bad in [None, Some("null"), Some("http://evil.example"), Some("http://127.0.0.1:1"), Some(elsewhere.as_str())] {
        for path in ["/login", "/logout", "/links", "/create", "/renew", "/import"] {
            let mut headers = vec![("Cookie", login.cookie.as_str()), ("Content-Type", "application/x-www-form-urlencoded"), ("X-CSRF-Token", &login.csrf)];
            headers.extend(bad.map(|o| ("Origin", o)));
            let body = form(&[("csrf", &login.csrf), ("id", "new"), ("password", PASSWORD), ("confirm", "yes")]);
            let reply = site.request("POST", path, &headers, body.as_bytes());
            assert_eq!(reply.status, 403, "{path} {bad:?}");
            assert!(reply.header("set-cookie").is_none());
        }
    }
    // the right origin, but no token or the token of another session
    for csrf in ["", "0", &other.csrf] {
        for path in ["/logout", "/links", "/create", "/renew"] {
            let headers = [("Cookie", login.cookie.as_str()), ("Origin", &origin), ("Content-Type", "application/x-www-form-urlencoded")];
            let reply = site.request("POST", path, &headers, form(&[("csrf", csrf), ("id", "plan"), ("confirm", "yes")]).as_bytes());
            assert_eq!(reply.status, 403, "{path} {csrf:?}");
        }
        let headers = [("Cookie", login.cookie.as_str()), ("Origin", &origin), ("X-CSRF-Token", csrf), ("X-Board-Name", "new")];
        assert_eq!(site.request("POST", "/import", &headers, &board_bytes("new")).status, 403);
    }
    assert_eq!(site.dir.snapshot(), before);
    assert_eq!(site.post("/links", &login, &[("id", "plan")]).status, 200, "the session is still there");
}

#[test]
fn another_name_for_this_server_is_refused() {
    let mut site = Site::start("rebinding", &["plan"]);
    let login = site.login();
    let port = site.addr.port();
    let evil = format!("evil.example:{port}");
    for host in ["evil.example", evil.as_str(), "127.0.0.1"] {
        for path in ["/", "/home.js", "/app/"] {
            let reply = site.request("GET", path, &[("Host", host), ("Cookie", &login.cookie)], b"");
            assert_eq!(reply.status, 421, "{host} {path}");
            assert!(!reply.body.contains("plan"));
        }
        let origin = format!("http://{host}");
        let body = form(&[("password", PASSWORD)]);
        assert_eq!(site.request("POST", "/login", &[("Host", host), ("Origin", &origin)], body.as_bytes()).status, 421);
    }
    assert_eq!(site.send(b"GET / HTTP/1.1\r\n\r\n".to_vec()).status, 421, "no Host at all");
    let two = format!("GET / HTTP/1.1\r\nHost: {}\r\nHost: evil.example\r\n\r\n", site.host());
    assert_eq!(site.send(two.into_bytes()).status, 421);
}

#[test]
fn every_answer_carries_the_protective_headers() {
    let mut site = Site::start("headers", &["plan"]);
    let login = site.login();
    let origin = site.origin();
    let long = "a".repeat(8_000);
    let replies = [
        site.get("/", None),
        site.get("/", Some(&login)),
        site.get("/home.js", None),
        site.get("/home.css", None),
        site.get("/nothing", None),
        site.get("/app/", None),
        site.request("PUT", "/", &[], b""),
        site.request("GET", "/links", &[], b""),
        site.request("GET", "/", &[("Host", "evil.example")], b""),
        site.request("POST", "/links", &[("Origin", "null")], b""),
        site.request("POST", "/links", &[("Origin", &origin)], b""),
        site.request("POST", "/login", &[("Origin", &origin)], long.as_bytes()),
        site.try_password("wrong password"),
        site.try_password(PASSWORD),
        site.post("/links", &login, &[("id", "plan")]),
        site.send(format!("GET / HTTP/1.0\r\nHost: {}\r\n\r\n", site.host()).into_bytes()),
    ];
    let statuses: Vec<u16> = replies.iter().map(|r| r.status).collect();
    assert_eq!(statuses, [200, 200, 200, 200, 404, 404, 405, 405, 421, 403, 401, 413, 401, 303, 200, 505]);
    let csp = "default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self'; connect-src 'self'; form-action 'self'; frame-ancestors 'none'; base-uri 'none'";
    for reply in &replies {
        let status = reply.status;
        assert_eq!(reply.header("content-security-policy"), Some(csp), "{status}");
        assert_eq!(reply.header("x-frame-options"), Some("DENY"), "{status}");
        assert_eq!(reply.header("x-content-type-options"), Some("nosniff"), "{status}");
        // not `no-referrer`: browsers then send `Origin: null` with a form, which could not be told from another site's
        assert_eq!(reply.header("referrer-policy"), Some("same-origin"), "{status}");
        assert_eq!(reply.header("cache-control"), Some("no-store"), "{status}");
        assert_eq!(reply.header("cross-origin-opener-policy"), Some("same-origin"), "{status}");
        assert!(reply.header("access-control-allow-origin").is_none());
    }
    // no script and no style in the pages themselves
    let page = site.get("/", Some(&login)).body;
    assert!(page.matches("<script").count() == 1 && page.contains("<script src=\"/home.js\"") && !page.contains("<style") && !page.contains(" style=\""));
}

/* ------------------------------------------------------------------------------------------------------------------ actions */

#[test]
fn a_board_is_created_listed_and_its_new_links_replace_the_former_ones() {
    let mut site = Site::start("actions", &[]);
    let login = site.login();
    let made = site.post("/create", &login, &[("id", "Mon sch\u{e9}ma")]);
    assert_eq!(made.status, 200, "{}", made.body);
    assert!(site.dir.board("Mon sch\u{e9}ma").is_file());
    assert!(site.get("/", Some(&login)).body.contains("<bdi>Mon sch\u{e9}ma</bdi>"));
    let former = site.ticket("Mon sch\u{e9}ma", Role::Edit);
    assert!(site.welcomed("first", &former));

    let links = site.post("/links", &login, &[("id", "Mon sch\u{e9}ma")]);
    assert_eq!(links.status, 200);
    assert_eq!(links.body.matches("inkboard://join").count(), 2, "{}", links.body);
    assert_eq!(links.body.matches(DEFAULT_WEB_PAGE).count(), 2);
    // no client served: nothing to open here
    assert!(!links.body.contains("href=\"/app/#"));

    // a first request only asks
    let before = site.dir.snapshot();
    let asked = site.post("/renew", &login, &[("id", "Mon sch\u{e9}ma")]);
    assert!(asked.status == 200 && asked.body.contains("will stop working") && asked.body.contains("name=\"confirm\""), "{}", asked.body);
    assert_eq!(site.dir.snapshot(), before);

    let renewed = site.post("/renew", &login, &[("id", "Mon sch\u{e9}ma"), ("confirm", "yes")]);
    assert_eq!(renewed.status, 200, "{}", renewed.body);
    assert!(!site.welcomed("second", &former), "the former link opens nothing");
    let new = site.ticket("Mon sch\u{e9}ma", Role::Edit);
    assert!(site.welcomed("third", &new));
    assert_ne!(site.post("/links", &login, &[("id", "Mon sch\u{e9}ma")]).body, links.body);
    let said = site.said();
    assert!(said.contains("[Mon sch\u{e9}ma] created from the home page") && said.contains("[Mon sch\u{e9}ma] new link keys"), "{said}");
}

#[test]
fn bad_names_taken_names_and_unknown_boards_change_nothing() {
    let mut site = Site::start("names", &["plan"]);
    let login = site.login();
    let before = site.dir.snapshot();
    let long = "x".repeat(101);
    for id in ["", "CON", "..", "../up", "a/b", "a\\b", "<script>", " x", "x.", "a\u{202e}b", long.as_str(), "plan", "PLAN"] {
        let reply = site.post("/create", &login, &[("id", id)]);
        assert_eq!(reply.status, 400, "{id:?}");
        assert!(!reply.body.contains("<script>"), "{}", reply.body);
        assert_eq!(site.import(&login, id, &board_bytes("x")).status, 400, "{id:?}");
    }
    for path in ["/links", "/renew"] {
        assert_eq!(site.post(path, &login, &[("id", "other"), ("confirm", "yes")]).status, 400);
        assert_eq!(site.post(path, &login, &[("id", "<b>x</b>"), ("confirm", "yes")]).status, 400);
    }
    assert_eq!(site.dir.snapshot(), before);
    assert!(!site.dir.0.parent().unwrap().join("up.inkboard").exists());
}

#[test]
fn an_imported_board_is_rewritten_and_never_replaces_another() {
    let mut site = Site::start("import", &["plan"]);
    let login = site.login();
    let sent = br#"{"format":"inkboard","version":2,"extra":"not understood","document":{"name":"Sent","pages":[],"added":"not understood"}}"#;
    let reply = site.import(&login, "from outside", sent);
    assert_eq!(reply.status, 200, "{}", reply.body);
    let written = std::fs::read_to_string(site.dir.board("from outside")).unwrap();
    assert!(!written.contains("not understood"), "{written}");
    assert_eq!(serial::from_json(&written).unwrap().name, "Sent");
    assert!(site.server.boards().iter().any(|b| b.id == "from outside"));
    let original = std::fs::read(site.dir.board("plan")).unwrap();
    for id in ["plan", "Plan"] {
        assert_eq!(site.import(&login, id, &board_bytes("other")).status, 400);
    }
    assert_eq!(std::fs::read(site.dir.board("plan")).unwrap(), original);
    // a file that appeared since the last look at the folder is not replaced either
    std::fs::write(site.dir.board("late"), "someone else's").unwrap();
    assert_eq!(site.import(&login, "late", &board_bytes("other")).status, 400);
    assert_eq!(std::fs::read_to_string(site.dir.board("late")).unwrap(), "someone else's");
    assert!(site.said().contains("[from outside] imported from the home page"));
}

#[test]
fn hostile_files_are_refused_and_leave_nothing() {
    let mut site = Site::start("hostile", &["plan"]);
    let login = site.login();
    let before = site.dir.snapshot();
    let deep = format!(r#"{{"format":"inkboard","version":2,"document":{{"name":"x","pages":{}{}}}}}"#, "[".repeat(100_000), "]".repeat(100_000));
    let newer = br#"{"format":"inkboard","version":99,"document":{"name":"x","pages":[]}}"#;
    let other = br#"{"format":"something","version":1,"document":{"name":"x","pages":[]}}"#;
    for (bytes, said) in [
        (&[0xff, 0xfe, 0x00, 0x01][..], "not UTF-8"),
        (b"", "not a board"),
        (b"not json at all, secret-content", "not a board"),
        (other, "not a board"),
        (deep.as_bytes(), "not a board"),
        (newer, "newer version"),
    ] {
        let reply = site.import(&login, "new", bytes);
        assert_eq!(reply.status, 400, "{said}");
        assert!(reply.body.contains(said), "{}", reply.body);
        assert!(!reply.body.contains("secret-content"));
    }
    // over the limit: said from the announced length, and counted when none is announced
    let origin = site.origin();
    let length = (33 << 20).to_string();
    let headers = [("Cookie", login.cookie.as_str()), ("Origin", &origin), ("X-CSRF-Token", &login.csrf), ("X-Board-Name", "new")];
    let mut announced = headers.to_vec();
    announced.push(("Content-Length", &length));
    assert_eq!(site.request("POST", "/import", &announced, b"").status, 413);
    let mut chunked = format!("POST /import HTTP/1.1\r\nHost: {}\r\nTransfer-Encoding: chunked\r\n", site.host());
    for (name, value) in headers {
        let _ = write!(chunked, "{name}: {value}\r\n");
    }
    let _ = write!(chunked, "\r\n{:x}\r\n{}\r\n0\r\n\r\n", (1 << 20) + 1, " ".repeat((1 << 20) + 1));
    assert!([0, 413].contains(&site.send(chunked.into_bytes()).status));
    assert_eq!(site.dir.snapshot(), before);
    // depth in a field this version does not know is skipped without recursion, and never written
    let unknown_deep =
        format!(r#"{{"format":"inkboard","version":2,"z":{}{},"document":{{"name":"x","pages":[]}}}}"#, "[".repeat(100_000), "]".repeat(100_000));
    assert_eq!(site.import(&login, "skipped", unknown_deep.as_bytes()).status, 200);
    assert!(std::fs::metadata(site.dir.board("skipped")).unwrap().len() < 1_000);
}

#[test]
fn what_a_file_says_is_shown_as_text() {
    let mut site = Site::start("escape", &[]);
    let login = site.login();
    for (id, name) in [("markup", "<img src=x onerror=alert(1)>\"'&"), ("bidi", "abc\u{202e}gpj.exe")] {
        assert_eq!(site.import(&login, id, &board_bytes(name)).status, 200);
        let ticket = site.ticket(id, Role::Edit);
        // the name is known once the board is loaded
        assert!(site.welcomed(id, &ticket));
    }
    let page = site.get("/", Some(&login)).body;
    assert!(!page.contains("<img"), "{page}");
    assert!(page.contains("<bdi>&lt;img src=x onerror=alert(1)&gt;&quot;&#39;&amp;</bdi>"), "{page}");
    assert!(page.contains("<bdi>abc\u{202e}gpj.exe</bdi>"), "{page}");
}

#[test]
fn only_the_links_page_holds_a_link_and_the_log_holds_no_secret() {
    let mut site = Site::start("secrets", &["plan"]);
    let login = site.login();
    let ticket = site.ticket("plan", Role::Edit).encode();
    let view = site.ticket("plan", Role::View).encode();
    let links = site.post("/links", &login, &[("id", "plan")]);
    assert!(links.body.contains(&ticket) && links.body.contains(&view));
    let others = [
        site.get("/", Some(&login)),
        site.get("/links", Some(&login)),
        site.post("/create", &login, &[("id", "second")]),
        site.post("/renew", &login, &[("id", "plan")]),
        site.post("/renew", &login, &[("id", "plan"), ("confirm", "yes")]),
        site.import(&login, "third", &board_bytes("secret-content")),
        site.get(&format!("/join/{ticket}?t={ticket}"), None),
        site.get(&format!("/app/{ticket}"), None),
    ];
    let new = site.ticket("plan", Role::Edit).encode();
    for reply in &others {
        let all = format!("{}{}", reply.head, reply.body);
        assert!(!all.contains(&ticket) && !all.contains(&new) && !all.contains("inkboard://"), "{all}");
    }
    let said = site.said();
    let token = login.cookie.split('=').nth(1).unwrap();
    for secret in [PASSWORD, "horse", token, &login.csrf, &ticket, &view, &new, "inkboard://", "secret-content"] {
        assert!(!said.contains(secret), "{secret} in the log:\n{said}");
    }
    assert!(said.contains("POST /links 200"), "{said}");
}

#[test]
fn the_network_warning_is_on_the_pages_when_asked() {
    let mut site = Site::with("plain", &["plan"], |s| s.plain_warning = true);
    assert!(site.get("/", None).body.contains("without HTTPS"));
    let login = site.login();
    assert!(site.get("/", Some(&login)).body.contains("without HTTPS"));
    assert!(!Site::start("warned-not", &[]).get("/", None).body.contains("without HTTPS"));
}

/* ------------------------------------------------------------------------------------------------------------------- limits */

#[test]
fn a_busy_loop_answers_503_and_does_not_do_the_action_later() {
    let mut site = Site::with("busy", &[], |s| s.timing.registry = Duration::from_millis(200));
    let login = site.login();
    let origin = site.origin();
    let body = form(&[("csrf", &login.csrf), ("id", "later")]);
    let request = format!(
        "POST /create HTTP/1.1\r\nHost: {}\r\nOrigin: {origin}\r\nCookie: {}\r\nContent-Length: {}\r\n\r\n{body}",
        site.host(),
        login.cookie,
        body.len()
    );
    // nobody turns the loop meanwhile
    let reply = Reply::parse(&exchange(site.addr, request.as_bytes()));
    assert_eq!(reply.status, 503, "{}", reply.body);
    assert!(reply.body.contains("try again"));
    for _ in 0..20 {
        site.turn();
    }
    assert!(!site.dir.board("later").exists());
}

#[test]
fn slow_large_and_numerous_requests_are_closed_while_the_boards_go_on() {
    let mut site = Site::with("slow", &["plan"], |s| {
        s.timing.headers = Duration::from_millis(500);
        s.timing.request = Duration::from_secs(1);
    });
    let addr = site.addr;
    let started = Instant::now();
    // 64 KiB of headers
    let huge = format!("GET / HTTP/1.1\r\nHost: {}\r\nX-Fill: {}\r\n\r\n", site.host(), "a".repeat(64 << 10));
    assert_ne!(site.send(huge.into_bytes()).status, 200);
    // a hundred connections that say next to nothing
    let mut held: Vec<TcpStream> = (0..100)
        .map(|_| {
            let mut stream = TcpStream::connect(addr).unwrap();
            // before writing: macOS refuses to set it on a connection the server has already closed
            let _ = stream.set_read_timeout(Some(Duration::from_secs(20)));
            let _ = stream.write_all(b"GET / HT");
            stream
        })
        .collect();
    let ticket = site.ticket("plan", Role::Edit);
    assert!(site.welcomed("a guest", &ticket));
    // all closed by the server
    site.during(move || {
        for stream in &mut held {
            let _ = stream.read_to_end(&mut Vec::new());
        }
    });
    // a body that never comes
    let origin = site.origin();
    let slow = format!("POST /login HTTP/1.1\r\nHost: {}\r\nOrigin: {origin}\r\nContent-Length: 100\r\n\r\npass", site.host());
    assert_ne!(site.send(slow.into_bytes()).status, 303);
    assert!(started.elapsed() < Duration::from_secs(15));
    assert_eq!(site.get("/", None).status, 200);
}

/* --------------------------------------------------------------------------------------------------------------- web client */

const VERSION: &str = env!("CARGO_PKG_VERSION");
const HASHED: &str = "inkboard-0123456789abcdef.js";

/// A folder that looks like a built client, in `<dir>/web`, with a file beside it that must never be served.
fn fake_client(dir: &Dir, version: &str) -> PathBuf {
    let web = dir.0.join("web");
    std::fs::create_dir_all(web.join("snippets/x-0123456789abcdef")).unwrap();
    std::fs::write(web.join("index.html"), "<!DOCTYPE html>the client").unwrap();
    std::fs::write(web.join(HASHED), "x".repeat(300_000)).unwrap();
    std::fs::write(web.join("inkboard-0123456789abcdef_bg.wasm"), "wasm").unwrap();
    std::fs::write(web.join("snippets/x-0123456789abcdef/inline0.js"), "snippet").unwrap();
    std::fs::write(web.join("icons.bin"), "icons").unwrap();
    std::fs::write(web.join(".hidden"), "outside-secret").unwrap();
    std::fs::write(web.join(VERSION_FILE), format!("{version}\n")).unwrap();
    std::fs::write(dir.0.join("secret"), "outside-secret").unwrap();
    web
}

#[test]
fn a_client_of_another_version_is_refused() {
    let dir = Dir::new("version");
    let web = fake_client(&dir, VERSION);
    assert!(WebDir::open(&web, VERSION).is_ok());
    for wrong in ["0.0.0", "", "999"] {
        std::fs::write(web.join(VERSION_FILE), wrong).unwrap();
        assert!(WebDir::open(&web, VERSION).is_err(), "{wrong:?}");
    }
    std::fs::remove_file(web.join(VERSION_FILE)).unwrap();
    assert!(WebDir::open(&web, VERSION).is_err());
    std::fs::write(web.join(VERSION_FILE), VERSION).unwrap();
    std::fs::remove_file(web.join("index.html")).unwrap();
    assert!(WebDir::open(&web, VERSION).is_err());
    assert!(WebDir::open(&dir.0.join("nothing"), VERSION).is_err());
}

#[test]
fn the_client_is_served_to_everybody_and_nothing_outside_it() {
    let files = Dir::new("client-files");
    let web = fake_client(&files, VERSION);
    // links are not followed (making one needs a right that not every Windows account has)
    let linked = {
        #[cfg(unix)]
        let made = std::os::unix::fs::symlink(files.0.join("secret"), web.join("link")).and_then(|()| std::os::unix::fs::symlink(&files.0, web.join("up")));
        #[cfg(windows)]
        let made = std::os::windows::fs::symlink_file(files.0.join("secret"), web.join("link"))
            .and_then(|()| std::os::windows::fs::symlink_dir(&files.0, web.join("up")));
        made.is_ok()
    };
    if !linked {
        eprintln!("no right to make symbolic links: they are not tried");
    }
    let mut site = Site::with("client", &["plan"], |s| s.web = Some(WebDir::open(&web, VERSION).unwrap()));

    let index = site.get("/app/", None);
    assert_eq!((index.status, index.body.as_str()), (200, "<!DOCTYPE html>the client"));
    assert_eq!(index.header("content-type"), Some("text/html; charset=utf-8"));
    assert_eq!(index.header("cache-control"), Some("no-cache"));
    for (path, kind, cache) in [
        (format!("/app/{HASHED}"), "text/javascript; charset=utf-8", "public, max-age=31536000, immutable"),
        ("/app/inkboard-0123456789abcdef_bg.wasm".to_owned(), "application/wasm", "public, max-age=31536000, immutable"),
        ("/app/snippets/x-0123456789abcdef/inline0.js".to_owned(), "text/javascript; charset=utf-8", "no-cache"),
        ("/app/icons.bin".to_owned(), "application/octet-stream", "no-cache"),
    ] {
        let reply = site.get(&path, None);
        assert_eq!((reply.status, reply.header("content-type"), reply.header("cache-control")), (200, Some(kind), Some(cache)), "{path}");
        assert_eq!(reply.header("content-length"), Some(reply.body.len().to_string().as_str()), "{path}");
        assert_eq!(reply.header("x-frame-options"), Some("DENY"));
        assert_eq!(reply.header("x-content-type-options"), Some("nosniff"));
        assert_eq!(reply.header("referrer-policy"), Some("no-referrer"));
        assert!(reply.header("content-security-policy").unwrap().contains("frame-ancestors 'none'"));
        assert!(reply.header("set-cookie").is_none());
    }
    assert_eq!(site.get(&format!("/app/{HASHED}"), None).body.len(), 300_000);
    let bare = site.get("/app", None);
    assert_eq!((bare.status, bare.header("location")), (308, Some("/app/")));

    let long = format!("/app/{}", "a".repeat(5_000));
    let mut outside: Vec<&str> = vec![
        "/app/../secret",
        "/app/%2e%2e/secret",
        "/app/..%2fsecret",
        "/app/%2E%2E%5Csecret",
        "/app/snippets/../../secret",
        "/app/..\\secret",
        "/app/snippets",
        "/app/snippets/",
        "/app//index.html",
        "/app/./index.html",
        "/app/.hidden",
        "/app/index.html.",
        "/app/index.html::$DATA",
        "/app/CON",
        "/app/c:/windows/win.ini",
        "/app/nothing.js",
        &long,
    ];
    if linked {
        outside.extend(["/app/link", "/app/up/secret"]);
    }
    for path in outside {
        let reply = site.get(path, None);
        assert_eq!(reply.status, 404, "{path}");
        assert!(!reply.body.contains("outside-secret"), "{path}");
    }
    assert_eq!(site.request("POST", "/app/", &[], b"").status, 405);

    // the links page now opens the board on the client served here, the ticket after the `#`
    let login = site.login();
    let page = site.post("/links", &login, &[("id", "plan")]);
    for role in [Role::Edit, Role::View] {
        let ticket = site.ticket("plan", role).encode();
        assert!(page.body.contains(&format!("href=\"/app/#{ticket}\" target=\"_blank\" rel=\"noopener noreferrer\"")), "{}", page.body);
    }
    let said = site.said();
    assert!(said.contains("GET /app/ 200") && !said.contains("secret") && !said.contains("win.ini"), "{said}");
}

#[test]
fn without_a_client_there_is_no_app() {
    let mut site = Site::start("no-client", &["plan"]);
    for path in ["/app", "/app/", "/app/index.html"] {
        assert_eq!(site.get(path, None).status, 404, "{path}");
    }
}

/* ------------------------------------------------------------------------------------------- sleep and large imports */

/// A clock whose monotonic part stops while the machine sleeps, as on Linux, and whose wall part goes on.
#[derive(Default)]
struct SleepyClock {
    monotonic: AtomicU64,
    wall: AtomicU64,
}

impl SleepyClock {
    /// Time that passes while the machine is awake.
    fn awake(&self, ms: u64) {
        self.monotonic.fetch_add(ms, Ordering::SeqCst);
        self.wall.fetch_add(ms, Ordering::SeqCst);
    }
    /// Time that passes while it sleeps.
    fn asleep(&self, ms: u64) {
        self.wall.fetch_add(ms, Ordering::SeqCst);
    }
}

impl Clock for SleepyClock {
    fn now(&self) -> u64 {
        self.monotonic.load(Ordering::SeqCst)
    }
    fn wall(&self) -> u64 {
        self.wall.load(Ordering::SeqCst).max(self.monotonic.load(Ordering::SeqCst))
    }
    fn wait(&self, ms: u64) -> Pin<Box<dyn Future<Output = ()> + Send>> {
        self.awake(ms);
        Box::pin(std::future::ready(()))
    }
}

fn sleepy_site(name: &str) -> (Site, Arc<SleepyClock>) {
    let clock = Arc::new(SleepyClock::default());
    let shared = clock.clone();
    let site = Site::with(name, &["plan"], move |s| s.clock = shared);
    (site, clock)
}

#[test]
fn a_session_ends_after_its_hours_even_if_the_machine_slept_through_them() {
    let (mut site, clock) = sleepy_site("sleep-session");
    let login = site.login();
    assert_eq!(site.get("/", Some(&login)).status, 200);
    // a night of sleep: the monotonic clock did not move
    clock.asleep(SESSION_IDLE_MS + 60_000);
    let page = site.get("/", Some(&login));
    assert!(page.body.contains("name=\"password\""), "the session is over: {}", page.body);
    // awake time counts as before
    let login = site.login();
    clock.awake(SESSION_IDLE_MS - 60_000);
    assert!(site.get("/", Some(&login)).body.contains("Log out"), "still open after less than the limit");
}

#[test]
fn a_connection_that_hangs_is_closed_by_the_time_of_the_system_after_a_sleep() {
    let (mut site, clock) = sleepy_site("sleep-connection");
    let addr = site.addr;
    // headers sent, then nothing: the real timers would keep it for a minute
    let mut held = TcpStream::connect(addr).unwrap();
    let _ = held.write_all(format!("POST /login HTTP/1.1\r\nHost: {}\r\nContent-Length: 100\r\n\r\npass", site.host()).as_bytes());
    held.set_read_timeout(Some(Duration::from_secs(8))).unwrap();
    std::thread::sleep(Duration::from_millis(100));
    // the machine sleeps for ten minutes
    clock.asleep(600_000);
    let started = Instant::now();
    let closed = site.during(move || held.read_to_end(&mut Vec::new()).is_ok());
    assert!(closed, "the connection should have been closed, not left to the timeout of the read");
    assert!(started.elapsed() < Duration::from_secs(5), "closed within a few seconds, not after the timers: {:?}", started.elapsed());
}

#[test]
fn a_sleep_never_shortens_a_block_after_failed_tries() {
    let (mut site, clock) = sleepy_site("sleep-block");
    for _ in 0..25 {
        site.try_password("wrong wrong wrong");
    }
    assert_eq!(site.try_password(PASSWORD).status, 429, "blocked");
    clock.asleep(10 * 60_000);
    assert_eq!(site.try_password(PASSWORD).status, 429, "the block is counted in time awake: a sleep does not lift it");
}

#[test]
fn a_large_import_is_read_off_the_thread_of_the_page() {
    let mut site = Site::with("big-import", &["plan"], |s| s.max_import = 200 << 20);
    let login = site.login();
    let mut doc = Document::new("Big");
    let template = {
        use inkboard_core::geom::Frame;
        use inkboard_core::model::Object;
        use inkboard_core::style::Style;
        Object::new_box(
            inkboard_core::BoxGeom::Rect,
            Frame::new(0.0, 0.0, 100.0, 60.0),
            Style::default(),
            inkboard_core::Label::new("text", 16.0, inkboard_core::Align::Center),
        )
    };
    doc.pages[0].objects = (0..150_000)
        .map(|i| {
            let mut o = template.clone();
            o.id = format!("o{i}").as_str().into();
            o
        })
        .collect();
    let bytes = serial::to_json(&doc, false).into_bytes();
    let (addr, host, origin) = (site.addr, site.host(), site.origin());
    let head = format!(
        "POST /import HTTP/1.1\r\nHost: {host}\r\nOrigin: {origin}\r\nCookie: {}\r\nX-CSRF-Token: {}\r\nX-Board-Name: big\r\nContent-Length: {}\r\n\r\n",
        login.cookie,
        login.csrf,
        bytes.len()
    );
    let (page_wait, import_took) = site.during(move || {
        let sent = Instant::now();
        let importer = std::thread::spawn(move || {
            let mut all = head.into_bytes();
            all.extend_from_slice(&bytes);
            let reply = Reply::parse(&exchange(addr, &all));
            (reply.status, sent.elapsed())
        });
        // the whole body has gone, and the page is being read
        std::thread::sleep(Duration::from_millis(600));
        let asked = Instant::now();
        let page = Reply::parse(&exchange(addr, format!("GET /home.css HTTP/1.1\r\nHost: {host}\r\n\r\n").as_bytes()));
        assert_eq!(page.status, 200);
        let waited = asked.elapsed();
        let (status, took) = importer.join().unwrap();
        assert_eq!(status, 200);
        (waited, took)
    });
    assert!(import_took > Duration::from_millis(900), "the file was too quick to read for this test to mean anything: {import_took:?}");
    assert!(page_wait < import_took / 3, "the page waited {page_wait:?} for an import of {import_took:?}");
}

/* ------------------------------------------------------------------------------------------------ one analysis at a time */

/// Holds the analysis of a file where it is, so that the tests see what happens meanwhile. It is a function, not a closure: the tests of
/// this group take `HELD` one after the other.
struct Hold {
    entered: bool,
    released: bool,
}

static HELD: (Mutex<Hold>, std::sync::Condvar) = (Mutex::new(Hold { entered: false, released: false }), std::sync::Condvar::new());
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

fn held_read(bytes: &[u8]) -> anyhow::Result<inkboard_server::folder::Imported> {
    let (lock, signal) = &HELD;
    let mut held = lock.lock().unwrap();
    held.entered = true;
    signal.notify_all();
    // bounded: a test that goes wrong must end, not wait for ever
    let until = Instant::now() + Duration::from_secs(8);
    while !held.released && Instant::now() < until {
        held = signal.wait_timeout(held, Duration::from_millis(50)).unwrap().0;
    }
    inkboard_server::folder::Imported::read(bytes)
}

fn hold_next_analysis() {
    *HELD.0.lock().unwrap() = Hold { entered: false, released: false };
}

fn wait_until_analysing() {
    let (lock, signal) = &HELD;
    let mut held = lock.lock().unwrap();
    while !held.entered {
        let (next, timeout) = signal.wait_timeout(held, Duration::from_secs(20)).unwrap();
        assert!(!timeout.timed_out(), "the analysis never began");
        held = next;
    }
}

fn release_analysis() {
    HELD.0.lock().unwrap().released = true;
    HELD.1.notify_all();
}

/// The bytes of a request to import `name`, as the page sends it.
fn import_request(site: &Site, login: &Login, name: &str) -> Vec<u8> {
    let body = board_bytes(name);
    let mut all = format!(
        "POST /import HTTP/1.1\r\nHost: {}\r\nOrigin: {}\r\nCookie: {}\r\nX-CSRF-Token: {}\r\nX-Board-Name: {name}\r\nContent-Length: {}\r\n\r\n",
        site.host(),
        site.origin(),
        login.cookie,
        login.csrf,
        body.len()
    )
    .into_bytes();
    all.extend_from_slice(&body);
    all
}

#[test]
fn a_second_import_is_refused_at_once_while_one_is_analysed_and_the_next_one_is_taken() {
    let _alone = ONE_AT_A_TIME.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut site = Site::with("one-at-a-time", &["plan"], |s| s.read_import = Some(held_read));
    let login = site.login();
    hold_next_analysis();
    let (addr, first, second, third) =
        (site.addr, import_request(&site, &login, "first"), import_request(&site, &login, "second"), import_request(&site, &login, "third"));
    let (busy, answered, after) = site.during(move || {
        let importer = std::thread::spawn(move || Reply::parse(&exchange(addr, &first)));
        wait_until_analysing();
        let started = Instant::now();
        let busy = Reply::parse(&exchange(addr, &second));
        let quick = started.elapsed();
        assert!(quick < Duration::from_secs(5), "the refusal waited {quick:?}");
        release_analysis();
        let answered = importer.join().unwrap();
        // the turn is back once the thread that held it has ended
        let mut after = Reply::parse(&exchange(addr, &third));
        for _ in 0..200 {
            if after.status != 503 {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
            after = Reply::parse(&exchange(addr, &third));
        }
        (busy, answered, after)
    });
    assert_eq!(busy.status, 503, "{}", busy.body);
    assert!(busy.body.contains("The server is busy: try again."), "{}", busy.body);
    assert_eq!(answered.status, 200, "{}", answered.body);
    assert_eq!(after.status, 200, "{}", after.body);
    assert!(site.dir.board("first").exists() && site.dir.board("third").exists(), "the files taken are written");
    assert!(!site.dir.board("second").exists(), "the refused one is not");
}

#[test]
fn a_connection_that_ends_during_the_analysis_does_not_give_the_turn_back() {
    let _alone = ONE_AT_A_TIME.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    // the connection is allowed so little time that it expires (and the client leaves) while the analysis is held
    let mut site = Site::with("abandoned", &["plan"], |s| {
        s.read_import = Some(held_read);
        s.timing = Timing { request: Duration::from_millis(300), import: Duration::from_millis(600), ..Timing::default() };
    });
    let login = site.login();
    hold_next_analysis();
    let (addr, first, second, third) =
        (site.addr, import_request(&site, &login, "first"), import_request(&site, &login, "second"), import_request(&site, &login, "third"));
    let (busy, after) = site.during(move || {
        let mut gone = TcpStream::connect(addr).unwrap();
        gone.write_all(&first).unwrap();
        wait_until_analysing();
        // the connection of the first import expires, and the client closes its side
        std::thread::sleep(Duration::from_millis(2_500));
        drop(gone);
        let busy = Reply::parse(&exchange(addr, &second));
        release_analysis();
        let mut after = Reply::parse(&exchange(addr, &third));
        for _ in 0..200 {
            if after.status != 503 {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
            after = Reply::parse(&exchange(addr, &third));
        }
        (busy, after)
    });
    assert_eq!(busy.status, 503, "the analysis still runs, so the turn is still taken: {}", busy.body);
    assert_eq!(after.status, 200, "{}", after.body);
}
