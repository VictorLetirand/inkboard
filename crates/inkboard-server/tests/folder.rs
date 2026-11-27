//! Every board of a folder from one server, on the simulated network with a virtual clock: nothing leaves the machine and no test
//! measures a duration.

use inkboard_core::editor::Editor;
use inkboard_core::geom::Frame;
use inkboard_core::model::{Document, ImageObj, Kind, Object};
use inkboard_core::style::Style;
use inkboard_core::{BoxGeom, Label, serial};
use inkboard_host::names::{NAME_MAX, clean_name};
use inkboard_host::{DEFAULT_WEB_PAGE, HostAddress, HostConfig, HostKeys, HostTransport, SessionHost};
use inkboard_server::folder::{
    ABSENCE_MS, BadId, BoardInfo, DEFAULT_MAX_BOARDS, Folder, FolderOptions, FolderServer, KEPT_DIR, MAX_ID_CHARS, Reply, Request, Revoke, SCAN_MS,
    SERVER_FILE, WallClock, check_id, fold_id,
};
use inkboard_server::router::{FIRST_FRAME_MS, Inbox, MAX_FIRST_FRAME, MAX_TRIES_PER_POLL, MAX_WAITING, MAX_WAITING_PER_PEER, Router};
use inkboard_server::save::{MAX_WAIT_MS, QUIET_MS, write_board_if};
use inkboard_server::state::{BoardState, ServerState, State, beside, lock};
use inkboard_session::assets::{chunks, hash_hex};
use inkboard_session::crypto::{FrameCipher, Link, SecureChannel, SeededEntropy, Side, Ticket, join_proof};
use inkboard_session::proto::{ByeReason, Hello, Message, ParticipantId, Resume, Role};
use inkboard_session::sim::{NetConfig, SimConn, SimNet, SimTransport};
use inkboard_session::transport::{Connection, Transport};
use inkboard_session::{Client, ClientConfig, ClientEvent, JsonCodec, WireOp};
use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

const HOST_ID: &str = "host";

/// A folder of its own for one test, removed at the end.
struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("inkboard-folder-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
    fn board(&self, id: &str) -> PathBuf {
        self.0.join(format!("{id}.inkboard"))
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct Guest {
    client: Client,
    conn: SimConn,
    chan: SecureChannel,
    events: Vec<ClientEvent>,
}

impl Guest {
    /// `name` is also the transport identity of the guest.
    fn new(net: &SimNet, name: &str, ticket: &Ticket) -> Self {
        let cfg = ClientConfig::new(name, ticket.role, join_proof(&ticket.key, name, ticket.role));
        let chan = SecureChannel::new(FrameCipher::new(&ticket.key, Side::Guest), Box::new(JsonCodec), Box::new(SeededEntropy::new(5)), 1 << 22);
        let conn = net.transport(name).connect(HOST_ID).unwrap();
        let mut client = Client::new(cfg);
        client.connect(net.now());
        Self { client, conn, chan, events: Vec::new() }
    }

    fn reconnect(&mut self, net: &SimNet, name: &str) {
        self.conn = net.transport(name).connect(HOST_ID).unwrap();
        self.client.connect(net.now());
    }

    fn lose_connection(&mut self) {
        self.conn.close();
        self.client.connection_lost();
    }

    fn pump(&mut self, now: u64) {
        while let Some(frame) = self.conn.recv() {
            if let Ok(msg) = self.chan.open(&frame) {
                let _ = self.client.handle(msg, now);
            }
        }
        self.client.tick(now);
        for m in self.client.take_outbox() {
            if let Ok(f) = self.chan.seal(&m) {
                let _ = self.conn.send(&f);
            }
        }
        self.events.extend(self.client.take_events());
    }

    fn has(&self, id: &str) -> bool {
        has(self.client.doc(), id)
    }

    fn put(&mut self, o: Object, now: u64) -> bool {
        let page = self.client.doc().pages[0].id.clone();
        self.client.edit(vec![WireOp::Put { page, object: Box::new(o) }], now).is_some()
    }
}

fn boxed(id: &str, x: f64) -> Object {
    let mut o = Object::new_box(BoxGeom::Rect, Frame::new(x, 0.0, 100.0, 60.0), Style::default(), Label::default());
    o.id = id.into();
    o
}

fn has(doc: &Document, id: &str) -> bool {
    doc.pages[0].get(&id.into()).is_some()
}

fn ticket_of(keys: &HostKeys, role: Role) -> Ticket {
    keys.ticket(role, HOST_ID, &[]).unwrap()
}

/// The 64-digit values of a state file.
fn secrets(text: &str) -> Vec<&str> {
    text.split('"').filter(|part| part.len() == 64).collect()
}

/* ------------------------------------------------------------------------------------------------------------ names, state */

#[test]
fn names_with_spaces_and_accents_are_identifiers() {
    for id in ["plan", "Mon sch\u{e9}ma", "Plan (v2)", "été 2026", "a..b", "CONSOLE", "com10", "Mon CON", "日本", &"é".repeat(MAX_ID_CHARS)] {
        assert_eq!(check_id(id), Ok(()), "{id:?}");
    }
}

#[test]
fn hostile_names_are_not_identifiers() {
    for (id, why) in [
        ("", BadId::Empty),
        (&"a".repeat(MAX_ID_CHARS + 1), BadId::TooLong),
        (".cache", BadId::Edge),
        ("..", BadId::Edge),
        ("plan.", BadId::Edge),
        ("plan ", BadId::Edge),
        (" plan", BadId::Edge),
        ("a/b", BadId::Character),
        ("a\\b", BadId::Character),
        ("../up", BadId::Character),
        ("a:b", BadId::Character),
        ("a*b", BadId::Character),
        ("a?b", BadId::Character),
        ("a\"b", BadId::Character),
        ("a<b", BadId::Character),
        ("a>b", BadId::Character),
        ("a|b", BadId::Character),
        ("a\nb", BadId::Character),
        ("a\tb", BadId::Character),
        ("a\u{7}b", BadId::Character),
        ("pl\u{200B}an", BadId::Character),
        ("pl\u{202E}an", BadId::Character),
        ("pl\u{3164}an", BadId::Character),
        ("pl\u{2028}an", BadId::Character),
        ("pl\u{A0}an", BadId::Character),
        ("CON", BadId::Reserved),
        ("nul", BadId::Reserved),
        ("Com1", BadId::Reserved),
        ("LPT9", BadId::Reserved),
        ("COM¹", BadId::Reserved),
        ("aux.old", BadId::Reserved),
        ("prn .x", BadId::Reserved),
    ] {
        assert_eq!(check_id(id), Err(why), "{id:?}");
    }
}

#[test]
fn identifiers_that_differ_by_case_only_are_the_same() {
    assert_eq!(fold_id("Mon Sch\u{e9}ma"), fold_id("mon SCH\u{c9}MA"));
    assert_ne!(fold_id("plan"), fold_id("plans"));
}

#[test]
fn a_board_of_a_folder_keeps_two_keys_and_a_count_and_never_shows_them() {
    let dir = Dir::new("board-state");
    let path = beside(&dir.board("plan"), ".serve");
    assert_eq!(BoardState::load(&path, "plan").unwrap(), None);
    let mut state = BoardState::fresh("plan").unwrap();
    let first = state.next_start().unwrap();
    assert!(state.next_start().unwrap() > first);
    state.save(&path).unwrap();
    assert_eq!(BoardState::load(&path, "plan").unwrap(), Some(state.clone()));
    let stored = std::fs::read_to_string(&path).unwrap();
    assert!(stored.contains("\"version\": 2") && !stored.contains("identity") && !stored.contains("relay"), "{stored}");
    let secrets = secrets(&stored);
    assert_eq!(secrets.len(), 2);
    let shown = format!("{state:?}");
    assert!(secrets.iter().all(|s| !shown.contains(s)) && !shown.contains("keys"), "{shown}");
    #[cfg(unix)]
    assert_eq!(std::os::unix::fs::PermissionsExt::mode(&std::fs::metadata(&path).unwrap().permissions()) & 0o777, 0o600);

    let same_twice = stored.replace(secrets[1], secrets[0]);
    for damaged in ["", "{", "{\"version\": 2}", &stored.replace("\"version\": 2", "\"version\": 3"), &stored.replace(secrets[0], "zz"), &same_twice] {
        std::fs::write(&path, damaged).unwrap();
        let error = format!("{:#}", BoardState::load(&path, "plan").unwrap_err());
        assert!(secrets.iter().all(|s| !error.contains(s)), "{error}");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), damaged, "left as it was");
    }

    // made for one board: another cannot use it; a name that differs by case only is the same board
    state.save(&path).unwrap();
    assert_eq!(BoardState::load(&path, "PLAN").unwrap(), Some(state));
    let error = format!("{:#}", BoardState::load(&path, "plan 2").unwrap_err());
    assert!(error.contains("another name") && error.contains("delete it") && error.contains("plan.inkboard.serve"), "{error}");
    assert!(secrets.iter().all(|s| !error.contains(s)), "{error}");
}

#[test]
fn neither_mode_takes_over_the_state_of_the_other() {
    let dir = Dir::new("versions");
    let path = beside(&dir.board("plan"), ".serve");

    State::fresh().unwrap().save(&path).unwrap();
    let alone = std::fs::read_to_string(&path).unwrap();
    let error = format!("{:#}", BoardState::load(&path, "plan").unwrap_err());
    assert!(error.contains("serve <file>") && error.contains("delete it"), "{error}");
    assert!(secrets(&alone).iter().all(|s| !error.contains(s)), "{error}");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), alone, "left as it was");

    BoardState::fresh("plan").unwrap().save(&path).unwrap();
    let folded = std::fs::read_to_string(&path).unwrap();
    let error = format!("{:#}", State::load_or_fresh(&path).unwrap_err());
    assert!(error.contains("served folder"), "{error}");
    assert!(secrets(&folded).iter().all(|s| !error.contains(s)), "{error}");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), folded, "left as it was");
}

#[test]
fn the_identity_of_a_folder_is_kept_never_shown_and_never_replaced_when_damaged() {
    let dir = Dir::new("server-state");
    let path = dir.0.join("server.json");
    let mut state = ServerState::load_or_fresh(&path).unwrap();
    assert!(!path.exists(), "reading creates nothing");
    state.relay = Some("https://relay.example/".to_owned());
    state.starts = 3;
    state.save(&path).unwrap();
    assert_eq!(ServerState::load_or_fresh(&path).unwrap(), state);
    let stored = std::fs::read_to_string(&path).unwrap();
    let secret = secrets(&stored)[0];
    let shown = format!("{state:?}");
    assert!(!shown.contains(secret) && !shown.contains("identity"), "{shown}");
    #[cfg(unix)]
    assert_eq!(std::os::unix::fs::PermissionsExt::mode(&std::fs::metadata(&path).unwrap().permissions()) & 0o777, 0o600);

    for damaged in ["", "{", "{\"version\": 1}", &stored.replace("\"version\": 1", "\"version\": 9"), &stored.replace(secret, "zz")] {
        std::fs::write(&path, damaged).unwrap();
        let error = format!("{:#}", ServerState::load_or_fresh(&path).unwrap_err());
        assert!(!error.contains(secret), "{error}");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), damaged, "left as it was");
    }
}

/* ------------------------------------------------------------------------------------------------------------------ router */

fn some_keys(seed: u64) -> HostKeys {
    HostKeys::generate(&mut SeededEntropy::new(seed)).unwrap()
}

fn sealed(ticket: &Ticket, plain: &[u8]) -> Vec<u8> {
    FrameCipher::new(&ticket.key, Side::Guest).seal(plain, &mut SeededEntropy::new(9)).unwrap()
}

/// Which of `keys` opens the frame, counting the questions asked.
fn owner<'a>(keys: &'a [HostKeys], asked: &'a mut usize) -> impl FnMut(&[u8]) -> Option<usize> + 'a {
    move |frame| {
        *asked += 1;
        keys.iter().position(|k| k.open_first(frame).is_ok())
    }
}

fn nobody(_: &[u8]) -> Option<()> {
    None
}

#[test]
fn the_first_frame_names_the_session_and_is_given_to_it_again() {
    let net = SimNet::new(1, NetConfig::ideal());
    let mut router = Router::new(Box::new(net.transport(HOST_ID)));
    let keys = [some_keys(1), some_keys(2)];
    let mut asked = 0;
    let mut late = net.transport("late").connect(HOST_ID).unwrap();
    assert!(router.poll(net.now(), owner(&keys, &mut asked)).is_empty());
    assert_eq!(router.waiting(), 1);

    let first = sealed(&ticket_of(&keys[1], Role::View), b"hello");
    late.send(&first).unwrap();
    late.send(b"second").unwrap();
    let mut taken = router.poll(net.now(), owner(&keys, &mut asked));
    assert_eq!(router.waiting(), 0);
    let (which, mut conn) = taken.pop().unwrap();
    assert!(taken.is_empty());
    assert_eq!((which, conn.peer()), (1, "late"));
    assert_eq!(conn.recv(), Some(first));
    assert_eq!(conn.recv().as_deref(), Some(&b"second"[..]));
    assert_eq!(conn.recv(), None);
    conn.send(b"back").unwrap();
    assert_eq!(late.recv().as_deref(), Some(&b"back"[..]));
    conn.close();
    assert!(!late.is_open());
}

#[test]
fn a_frame_no_key_opens_or_too_large_closes_the_connection_without_a_word() {
    let net = SimNet::new(1, NetConfig::ideal());
    let mut router = Router::new(Box::new(net.transport(HOST_ID)));
    let keys = [some_keys(1), some_keys(2)];
    let stranger = sealed(&ticket_of(&some_keys(3), Role::Edit), b"hello");
    // the right key, but far more than a hello
    let huge = sealed(&ticket_of(&keys[0], Role::Edit), &vec![0; MAX_FIRST_FRAME]);
    let mut asked = 0;
    for (name, frame) in [("a", &b""[..]), ("b", &b"not a frame at all"[..]), ("c", &stranger), ("d", &huge)] {
        let mut guest = net.transport(name).connect(HOST_ID).unwrap();
        guest.send(frame).unwrap();
        assert!(router.poll(net.now(), owner(&keys, &mut asked)).is_empty(), "{name}");
        assert!(!guest.is_open(), "{name}");
        assert_eq!(guest.recv(), None, "{name}: nothing is said");
        assert_eq!(router.waiting(), 0);
    }
    assert_eq!(asked, 3, "no key is tried on a frame that is too large");
}

#[test]
fn a_connection_that_says_nothing_is_closed_after_a_while() {
    let net = SimNet::new(1, NetConfig::ideal());
    let mut router = Router::new(Box::new(net.transport(HOST_ID)));
    let silent = net.transport("quiet").connect(HOST_ID).unwrap();
    let mut gone = net.transport("gone").connect(HOST_ID).unwrap();
    assert!(router.poll(net.now(), nobody).is_empty());
    gone.close();
    net.advance(FIRST_FRAME_MS - 1);
    router.poll(net.now(), nobody);
    assert_eq!(router.waiting(), 1, "the one that left is forgotten");
    assert!(silent.is_open());
    net.advance(1);
    router.poll(net.now(), nobody);
    assert!(!silent.is_open());
    assert_eq!(router.waiting(), 0);
}

#[test]
fn only_so_many_connections_wait_and_one_identity_cannot_take_them_all() {
    let net = SimNet::new(1, NetConfig::ideal());
    let mut router = Router::new(Box::new(net.transport(HOST_ID)));
    let one: Vec<SimConn> = (0..=MAX_WAITING_PER_PEER).map(|_| net.transport("greedy").connect(HOST_ID).unwrap()).collect();
    router.poll(net.now(), nobody);
    assert_eq!(router.waiting(), MAX_WAITING_PER_PEER);
    assert!(!one[MAX_WAITING_PER_PEER].is_open() && one[0].is_open());

    let many: Vec<SimConn> = (MAX_WAITING_PER_PEER..MAX_WAITING).map(|n| net.transport(&format!("p{n}")).connect(HOST_ID).unwrap()).collect();
    router.poll(net.now(), nobody);
    assert_eq!(router.waiting(), MAX_WAITING);
    assert!(many.iter().all(Connection::is_open));

    let closed = || one.iter().chain(&many).filter(|c| !c.is_open()).count();
    let before = closed();
    // a guest whose frame is already there needs no place
    let keys = [some_keys(1)];
    let mut ready = net.transport("ready").connect(HOST_ID).unwrap();
    ready.send(&sealed(&ticket_of(&keys[0], Role::Edit), b"hello")).unwrap();
    assert_eq!(router.poll(net.now(), owner(&keys, &mut 0)).len(), 1);
    assert_eq!(closed(), before);

    // a newcomer that has not spoken yet is not turned away, however young those waiting are: one of them gives its place
    let mut honest = net.transport("honest").connect(HOST_ID).unwrap();
    router.poll(net.now(), nobody);
    assert!(honest.is_open(), "strangers cannot keep the others out");
    assert_eq!(closed(), before + 1);
    assert_eq!(router.waiting(), MAX_WAITING);
    honest.send(&sealed(&ticket_of(&keys[0], Role::Edit), b"hello")).unwrap();
    assert_eq!(router.poll(net.now(), owner(&keys, &mut 0)).len(), 1);

    let last = net.transport("last").connect(HOST_ID).unwrap();
    router.poll(net.now(), nobody);
    router.release();
    assert!(!last.is_open());
}

#[test]
fn the_connection_that_gives_its_place_is_not_always_the_oldest() {
    let net = SimNet::new(1, NetConfig::ideal());
    let mut router = Router::new(Box::new(net.transport(HOST_ID)));
    let first: Vec<SimConn> = (0..MAX_WAITING).map(|n| net.transport(&format!("p{n}")).connect(HOST_ID).unwrap()).collect();
    router.poll(net.now(), nobody);
    let later: Vec<SimConn> = (0..8).map(|n| net.transport(&format!("q{n}")).connect(HOST_ID).unwrap()).collect();
    router.poll(net.now(), nobody);
    assert_eq!(router.waiting(), MAX_WAITING);
    assert!(later.last().is_some_and(Connection::is_open), "the newest is held");
    // by chance, the eight oldest would all have gone once in several billion runs
    assert!(first[..8].iter().any(Connection::is_open), "a stranger cannot tell who goes");
}

fn session(keys: &HostKeys, inbox: &Inbox, doc: Document) -> (SessionHost, Editor) {
    let ed = Editor::new(doc);
    let cfg = HostConfig { keys: Some(keys.clone()), auto_accept_view: true, entropy_seed: Some(11), ..HostConfig::default() };
    (SessionHost::start(cfg, &ed, Box::new(inbox.clone())).unwrap(), ed)
}

#[test]
fn a_session_says_whether_a_frame_is_for_it_with_current_or_revoked_keys() {
    let keys = some_keys(1);
    let (mut host, _ed) = session(&keys, &Inbox::default(), Document::new("one"));
    let old = sealed(&ticket_of(&keys, Role::Edit), b"hello");
    let other = sealed(&ticket_of(&some_keys(2), Role::Edit), b"hello");
    assert!(host.opens(&old) && !host.opens(&other) && !host.opens(b""));
    host.regenerate_links().unwrap();
    let new = sealed(&ticket_of(host.keys(), Role::View), b"hello");
    assert!(host.opens(&old) && host.opens(&new) && !host.opens(&other));
    assert!(host.members().is_empty() && host.pending().is_empty(), "asking changes nothing");
}

#[test]
fn each_link_reaches_its_own_session_through_one_listener() {
    let net = SimNet::new(3, NetConfig::ideal());
    let mut router = Router::new(Box::new(net.transport(HOST_ID)));
    let keys = [some_keys(1), some_keys(2)];
    let inboxes = [Inbox::default(), Inbox::default()];
    let mut sessions: Vec<(SessionHost, Editor)> = (0..2).map(|n| session(&keys[n], &inboxes[n], Document::new(&format!("board {n}")))).collect();
    let mut anna = Guest::new(&net, "Anna", &ticket_of(&keys[0], Role::Edit));
    let mut bob = Guest::new(&net, "Bob", &ticket_of(&keys[1], Role::Edit));
    for _ in 0..20 {
        net.advance(10);
        for (n, conn) in router.poll(net.now(), owner(&keys, &mut 0)) {
            inboxes[n].push(conn);
        }
        for (host, ed) in &mut sessions {
            host.poll(ed, net.now());
            for r in host.pending() {
                host.accept(r.request, r.key_role);
            }
        }
        anna.pump(net.now());
        bob.pump(net.now());
    }
    assert_eq!(anna.client.doc().name, "board 0");
    assert_eq!(bob.client.doc().name, "board 1");
    for (n, name) in [(0, "Anna"), (1, "Bob")] {
        assert_eq!(sessions[n].0.members().iter().map(|m| m.name.clone()).collect::<Vec<_>>(), [name]);
    }
}

/* ------------------------------------------------------------------------------------------------------------------ server */

fn options() -> FolderOptions {
    FolderOptions {
        name: "Server".to_owned(),
        max_guests: 3,
        max_boards: DEFAULT_MAX_BOARDS,
        address: HostAddress { host: HOST_ID.to_owned(), relays: Vec::new() },
        web_page: DEFAULT_WEB_PAGE.to_owned(),
        wall: WallClock::system(),
        entropy_seed: Some(11),
    }
}

struct Run {
    net: SimNet,
    server: FolderServer,
    log: Vec<String>,
}

impl Run {
    fn on(net: SimNet, dir: &Dir, options: FolderOptions) -> Self {
        let folder = Folder::open(&dir.0).unwrap();
        let listener = Box::new(net.transport(HOST_ID));
        let (server, log) = FolderServer::start(folder, options, listener, net.now()).unwrap();
        Self { net, server, log }
    }

    fn start(dir: &Dir) -> Self {
        Self::on(SimNet::new(3, NetConfig::ideal()), dir, options())
    }

    /// `ms` of virtual time, in steps of 10.
    fn pass(&mut self, ms: u64, guests: &mut [&mut Guest]) {
        for _ in 0..ms.div_ceil(10) {
            self.net.advance(10);
            let now = self.net.now();
            self.log.extend(self.server.step(now));
            for g in guests.iter_mut() {
                g.pump(now);
            }
        }
    }

    fn join(&mut self, name: &str, ticket: &Ticket) -> Guest {
        let mut g = Guest::new(&self.net, name, ticket);
        self.pass(100, &mut [&mut g]);
        g
    }

    fn ids(&self) -> Vec<String> {
        self.server.boards().into_iter().map(|b| b.id).collect()
    }

    fn loaded(&self) -> Vec<String> {
        self.server.boards().into_iter().filter(|b| b.loaded).map(|b| b.id).collect()
    }

    fn said(&self, part: &str) -> usize {
        self.log.iter().filter(|l| l.contains(part)).count()
    }

    fn stop(self) -> Vec<String> {
        let (log, result) = self.server.shutdown(self.net.now());
        result.unwrap();
        log
    }
}

/// The ticket of `role` in the `.links` file of a board.
fn ticket(dir: &Dir, id: &str, role: Role) -> Ticket {
    let text = std::fs::read_to_string(beside(&dir.board(id), ".links")).unwrap();
    let mut tickets = text.lines().filter_map(|l| l.strip_prefix("  application: ")).map(|l| Link::parse(l).unwrap().ticket);
    tickets.find(|t| t.role == role).unwrap()
}

fn make_board(dir: &Dir, id: &str) {
    serial::save(&Document::new(id), &dir.board(id)).unwrap();
}

fn with_boards(name: &str, ids: &[&str]) -> Dir {
    let dir = Dir::new(name);
    for id in ids {
        make_board(&dir, id);
    }
    dir
}

fn on_disk(path: &Path) -> Document {
    serial::load(path).unwrap()
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap()
}

/// What changes were kept of removed boards.
fn kept(dir: &Dir) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir.0.join(KEPT_DIR).join("removed")) else { return Vec::new() };
    entries.map(|e| e.unwrap().path()).collect()
}

fn told_to_leave(g: &Guest) -> bool {
    g.events.iter().any(|e| matches!(e, ClientEvent::Closed(ByeReason::HostLeft)))
}

fn send_image(g: &mut Guest, seed: u8) -> (String, Object) {
    let data: Vec<u8> = [&b"\x89PNG\r\n\x1a\n"[..], &[seed; 3_000]].concat();
    let hash = hash_hex(&data);
    for c in chunks(&data, &hash, 1_024) {
        g.client.send_ephemeral(Message::AssetChunk(c));
    }
    let image = ImageObj { frame: Frame::new(0.0, 0.0, 50.0, 50.0), asset: hash.as_str().into(), latex: None, mono: false, recolor: Vec::new() };
    let mut picture = Object::new(Kind::Image(image), Style::default());
    picture.id = "pic".into();
    (hash, picture)
}

#[test]
fn each_link_arrives_on_its_own_board_and_changes_and_files_stay_there() {
    let dir = with_boards("two", &["Mon sch\u{e9}ma", "Plan (v2)"]);
    let mut run = Run::start(&dir);
    assert_eq!(run.ids(), ["Mon sch\u{e9}ma", "Plan (v2)"]);
    assert!(run.loaded().is_empty(), "nothing is read before somebody comes");
    for id in run.ids() {
        assert_eq!(BoardState::load(&beside(&dir.board(&id), ".serve"), &id).unwrap().unwrap().starts, 0);
    }

    let mut anna = run.join("Anna", &ticket(&dir, "Mon sch\u{e9}ma", Role::Edit));
    assert_eq!(anna.client.doc().name, "Mon sch\u{e9}ma");
    assert_eq!(run.loaded(), ["Mon sch\u{e9}ma"]);
    let mut bob = run.join("Bob", &ticket(&dir, "Plan (v2)", Role::Edit));
    let mut vera = run.join("Vera", &ticket(&dir, "Plan (v2)", Role::View));
    assert_eq!(bob.client.doc().name, "Plan (v2)");
    assert!(!vera.put(boxed("nope", 0.0), run.net.now()), "read-only stays read-only");

    let (hash, picture) = send_image(&mut anna, 7);
    run.pass(100, &mut [&mut anna, &mut bob, &mut vera]);
    assert!(anna.put(picture, run.net.now()));
    assert!(anna.put(boxed("annas", 0.0), run.net.now()));
    assert!(bob.put(boxed("bobs", 200.0), run.net.now()));
    run.pass(QUIET_MS + 200, &mut [&mut anna, &mut bob, &mut vera]);

    let first = on_disk(&dir.board("Mon sch\u{e9}ma"));
    let second = on_disk(&dir.board("Plan (v2)"));
    assert!(has(&first, "annas") && has(&first, "pic") && !has(&first, "bobs"));
    assert!(has(&second, "bobs") && !has(&second, "annas") && !has(&second, "pic"));
    assert!(first.assets.contains_key(&hash.as_str().into()) && second.assets.is_empty());
    assert!(vera.has("bobs") && !vera.has("annas") && !anna.has("bobs"));
    let guests: Vec<usize> = run.server.boards().iter().map(|b| b.guests).collect();
    assert_eq!(guests, [1, 2]);
    assert_eq!(run.said("[Mon sch\u{e9}ma] guest \"Anna\" joined"), 1, "{:?}", run.log);
    assert_eq!(run.said("[Plan (v2)] guest \"Bob\" joined"), 1, "{:?}", run.log);

    // neither the log nor anything shown holds a key, a link or content
    let shown = format!("{:?} {:?}", run.server, Folder::open(&Dir::new("two-other").0).unwrap());
    let log = run.log.join("\n");
    for id in ["Mon sch\u{e9}ma", "Plan (v2)"] {
        let stored = read(&beside(&dir.board(id), ".serve"));
        for role in [Role::Edit, Role::View] {
            let link = ticket(&dir, id, role).encode();
            assert!(!log.contains(&link) && !shown.contains(&link));
        }
        assert!(secrets(&stored).iter().all(|s| !log.contains(s) && !shown.contains(s)));
    }
    assert!(secrets(&read(&dir.0.join(SERVER_FILE))).iter().all(|s| !log.contains(s) && !shown.contains(s)));
    assert!(!log.contains("inkboard://") && !log.contains("annas"));
}

#[test]
fn a_first_frame_that_no_board_opens_loads_nothing() {
    let dir = with_boards("stranger", &["plan"]);
    let mut run = Run::start(&dir);
    let right = ticket(&dir, "plan", Role::Edit);
    for (name, frame) in
        [("junk", b"junk".to_vec()), ("other", sealed(&ticket_of(&some_keys(7), Role::Edit), b"hello")), ("huge", sealed(&right, &vec![0; MAX_FIRST_FRAME]))]
    {
        let mut stranger = run.net.transport(name).connect(HOST_ID).unwrap();
        stranger.send(&frame).unwrap();
        run.pass(50, &mut []);
        assert!(!stranger.is_open(), "{name}");
        assert_eq!(stranger.recv(), None, "{name}");
    }
    assert!(run.loaded().is_empty(), "{:?}", run.loaded());
    assert_eq!(BoardState::load(&beside(&dir.board("plan"), ".serve"), "plan").unwrap().unwrap().starts, 0, "no numbers used");
}

#[test]
fn the_places_of_one_board_are_not_those_of_another() {
    let dir = with_boards("places", &["a", "b"]);
    let mut run = Run::on(SimNet::new(3, NetConfig::ideal()), &dir, FolderOptions { max_guests: 1, ..options() });
    let anna = run.join("Anna", &ticket(&dir, "a", Role::Edit));
    let bob = run.join("Bob", &ticket(&dir, "a", Role::Edit));
    let carl = run.join("Carl", &ticket(&dir, "b", Role::Edit));
    assert!(anna.client.has_snapshot() && carl.client.has_snapshot());
    assert!(!bob.client.has_snapshot());
}

#[test]
fn a_copied_serve_file_refuses_the_second_board() {
    let dir = with_boards("copied", &["a"]);
    Run::start(&dir).stop();
    // a copy named as file managers name them: its file name sorts before the original's
    make_board(&dir, "a - copy");
    // and edited to name the copy, so that only the keys tell
    let edited = read(&beside(&dir.board("a"), ".serve")).replace("\"board\": \"a\"", "\"board\": \"a - copy\"");
    assert!(edited.contains("a - copy"), "{}", edited.len());
    std::fs::write(beside(&dir.board("a - copy"), ".serve"), edited).unwrap();
    let copy = read(&beside(&dir.board("a - copy"), ".serve"));
    let mut run = Run::start(&dir);
    run.pass(3 * SCAN_MS, &mut []);
    assert_eq!(run.ids(), ["a"]);
    assert_eq!(run.said("[a - copy] not served: its link keys are those of \"a\""), 1, "{:?}", run.log);
    assert_eq!(read(&beside(&dir.board("a - copy"), ".serve")), copy);
    let anna = run.join("Anna", &ticket(&dir, "a", Role::Edit));
    assert_eq!(anna.client.doc().name, "a");

    std::fs::remove_file(beside(&dir.board("a - copy"), ".serve")).unwrap();
    run.pass(SCAN_MS, &mut []);
    assert_eq!(run.ids(), ["a", "a - copy"]);
}

/// The state file says which board it was made for: wherever it is copied or renamed, its links do not follow.
#[test]
fn a_state_file_taken_to_another_board_is_refused_whatever_the_order_of_names() {
    let dir = with_boards("bound", &["plan"]);
    Run::start(&dir).stop();
    let original = ticket(&dir, "plan", Role::Edit);
    // a name that comes before the original's
    make_board(&dir, "Copy of plan");
    std::fs::copy(beside(&dir.board("plan"), ".serve"), beside(&dir.board("Copy of plan"), ".serve")).unwrap();
    let copy = read(&beside(&dir.board("Copy of plan"), ".serve"));

    let mut run = Run::start(&dir);
    assert_eq!(run.ids(), ["plan"], "{:?}", run.log);
    assert_eq!(run.said("[Copy of plan] not served"), 1, "{:?}", run.log);
    assert_eq!(run.said("delete it to make new links"), 1, "{:?}", run.log);
    let anna = run.join("Anna", &original);
    assert_eq!(anna.client.doc().name, "plan");
    run.stop();

    // alone as well: the original is gone, and its links lead nowhere
    std::fs::remove_file(dir.board("plan")).unwrap();
    std::fs::remove_file(beside(&dir.board("plan"), ".serve")).unwrap();
    assert!(Folder::open(&dir.0).unwrap().new_links(&Revoke::Boards(vec!["Copy of plan".to_owned()])).is_err());
    let mut run = Run::start(&dir);
    assert!(run.ids().is_empty(), "{:?}", run.ids());
    let stale = run.join("Stale", &original);
    assert!(!stale.client.has_snapshot());
    assert_eq!(read(&beside(&dir.board("Copy of plan"), ".serve")), copy, "left as it was");

    // removing what the message names gives the board links of its own
    std::fs::remove_file(beside(&dir.board("Copy of plan"), ".serve")).unwrap();
    run.pass(SCAN_MS, &mut []);
    assert_eq!(run.ids(), ["Copy of plan"]);
    assert_ne!(ticket(&dir, "Copy of plan", Role::Edit).key, original.key);
}

#[test]
fn only_ordinary_files_with_safe_names_are_served() {
    let dir = with_boards("names", &["Mon sch\u{e9}ma", "Plan (v2)"]);
    let long = "a".repeat(MAX_ID_CHARS + 1);
    let hostile = [".cache", "pl\u{200B}an", "point.", &long];
    for id in hostile {
        make_board(&dir, id);
    }
    let text = read(&dir.board("Mon sch\u{e9}ma"));
    std::fs::write(dir.0.join("Upper.INKBOARD"), &text).unwrap();
    std::fs::write(dir.0.join("notes.txt"), "not a board").unwrap();
    std::fs::create_dir(dir.0.join("sub")).unwrap();
    std::fs::write(dir.0.join("sub").join("inner.inkboard"), &text).unwrap();
    std::fs::create_dir(dir.0.join("folder.inkboard")).unwrap();
    let outside = Dir::new("names-outside");
    make_board(&outside, "target");
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        make_board(&dir, "CON");
        make_board(&dir, "mon SCH\u{c9}MA");
        symlink(outside.board("target"), dir.board("link")).unwrap();
        // a link planted where a side file of the server goes
        make_board(&dir, "planted");
        symlink(outside.0.join("elsewhere"), beside(&dir.board("planted"), ".lock")).unwrap();
    }
    let mut run = Run::start(&dir);
    run.pass(3 * SCAN_MS, &mut []);
    // on Unix the two names that differ by case are there: the first in order is served
    let served = run.ids();
    assert_eq!(served.len(), 2, "{served:?}");
    assert!(served.contains(&"Plan (v2)".to_owned()), "{served:?}");
    assert_eq!(run.said("sub-folders are not served"), 2, "{:?}", run.log);
    for name in [".cache", "an.inkboard", "point.", &long, "Upper.INKBOARD"] {
        assert_eq!(run.said(name), 1, "{name}: {:?}", run.log);
    }
    assert_eq!(run.said("notes.txt") + run.said("inner"), 0);
    assert!(run.log.iter().all(|l| !l.contains('\u{200B}')), "hidden characters are shown for what they are");
    for id in hostile {
        assert!(!beside(&dir.board(id), ".serve").exists() && !beside(&dir.board(id), ".links").exists(), "{id:?}");
    }
    #[cfg(unix)]
    {
        assert_eq!(run.said("symbolic links are not served"), 2, "{:?}", run.log);
        assert_eq!(run.said("[planted] not served"), 1, "{:?}", run.log);
        assert_eq!(run.said("only by case"), 1, "{:?}", run.log);
        assert_eq!(run.said("reserved by Windows"), 1, "{:?}", run.log);
        assert!(!outside.0.join("elsewhere").exists(), "the planted link was not followed");
        assert!(!beside(&outside.board("target"), ".serve").exists());
    }
}

#[test]
fn a_file_added_while_serving_is_served_with_links_of_its_own() {
    let dir = Dir::new("added");
    let mut run = Run::start(&dir);
    assert!(run.ids().is_empty(), "{:?}", run.ids());
    make_board(&dir, "late");
    run.pass(SCAN_MS, &mut []);
    assert_eq!(run.ids(), ["late"]);
    // it says how to end the links, without naming the board in a command
    let links = read(&beside(&dir.board("late"), ".links"));
    let first = links.lines().next().unwrap();
    assert!(first.contains("--new-links") && !first.contains("late"), "{first}");
    let anna = run.join("Anna", &ticket(&dir, "late", Role::Edit));
    assert!(anna.client.has_snapshot());
}

/// A `.links` file tells how to end its links, and people paste what they read into a shell.
#[test]
fn nothing_in_a_links_file_comes_from_the_name_of_the_board_or_of_the_folder() {
    let dir = Dir::new("shell-$(echo folder)'`x`");
    let names = ["$(echo pwned)", "a`whoami`b", "x'; echo pwned; '", "x \u{2019}; echo pwned; \u{2018}", "plan & echo pwned", "${HOME}"];
    for name in names {
        make_board(&dir, name);
    }
    let mut run = Run::start(&dir);
    assert_eq!(run.ids().len(), names.len(), "the names stay allowed: {:?}", run.log);
    run.pass(100, &mut []);
    for name in names {
        let links = read(&beside(&dir.board(name), ".links"));
        assert!(links.contains("--new-links"), "{links}");
        assert!(!links.contains(name), "{links}");
        for special in ['$', '`', '\'', '"', ';', '&', '|', '\u{2018}', '\u{2019}'] {
            assert!(!links.contains(special), "{special:?} in {links}");
        }
    }
}

#[test]
fn no_more_boards_than_allowed() {
    let dir = with_boards("many", &["a", "b", "c"]);
    let mut run = Run::on(SimNet::new(3, NetConfig::ideal()), &dir, FolderOptions { max_boards: 2, ..options() });
    run.pass(3 * SCAN_MS, &mut []);
    assert_eq!(run.ids(), ["a", "b"]);
    assert_eq!(run.said("[c] not served: no more than 2 boards"), 1, "{:?}", run.log);
    assert!(!beside(&dir.board("c"), ".serve").exists());
    std::fs::remove_file(dir.board("a")).unwrap();
    run.pass(SCAN_MS, &mut []);
    assert_eq!(run.ids(), ["b", "c"]);
}

/// A board deleted while served, with a change not written yet: when the saver would write it, and when the folder is looked at
/// first.
#[test]
fn a_removed_board_stops_and_is_never_written_again() {
    for (name, edit_at) in [("removed-saver", 200), ("removed-scan", SCAN_MS - 300)] {
        let dir = with_boards(name, &["plan", "other"]);
        let mut run = Run::start(&dir);
        let link = ticket(&dir, "plan", Role::Edit);
        let mut anna = run.join("Anna", &link);
        let mut bob = run.join("Bob", &ticket(&dir, "other", Role::Edit));
        run.pass(edit_at - run.net.now().min(edit_at), &mut [&mut anna, &mut bob]);
        assert!(anna.put(boxed("unwritten", 0.0), run.net.now()));
        run.pass(100, &mut [&mut anna, &mut bob]);
        std::fs::remove_file(dir.board("plan")).unwrap();
        run.pass(MAX_WAIT_MS, &mut [&mut anna, &mut bob]);

        assert!(!dir.board("plan").exists(), "{name}: not brought back");
        assert_eq!(run.ids(), ["other"], "{name}");
        assert!(told_to_leave(&anna), "{name}: {:?}", anna.events);
        assert!(!told_to_leave(&bob), "{name}");
        let kept = kept(&dir);
        assert_eq!(kept.len(), 1, "{name}: {:?}", run.log);
        let file = kept[0].file_name().unwrap().to_str().unwrap();
        assert!(file.starts_with("plan-2") && file.len() == "plan-20261127-101500.inkboard".len(), "{file}");
        assert!(has(&on_disk(&kept[0]), "unwritten"), "{name}");

        let gone = run.join("Late", &link);
        assert!(!gone.client.has_snapshot(), "{name}");
        // the others go on
        assert!(bob.put(boxed("later", 0.0), run.net.now()));
        run.pass(QUIET_MS + 200, &mut [&mut bob]);
        assert!(has(&on_disk(&dir.board("other")), "later"), "{name}");
        run.stop();
        assert!(!dir.board("plan").exists(), "{name}");
    }
}

#[test]
fn a_removed_board_with_everything_written_leaves_nothing_aside() {
    let dir = with_boards("removed-clean", &["plan"]);
    let mut run = Run::start(&dir);
    let mut anna = run.join("Anna", &ticket(&dir, "plan", Role::Edit));
    assert!(anna.put(boxed("written", 0.0), run.net.now()));
    run.pass(QUIET_MS + 200, &mut [&mut anna]);
    std::fs::remove_file(dir.board("plan")).unwrap();
    run.pass(SCAN_MS, &mut [&mut anna]);
    assert!(told_to_leave(&anna) && run.ids().is_empty());
    assert!(kept(&dir).is_empty() && !dir.board("plan").exists());
}

#[test]
fn stopping_just_after_a_board_was_removed_keeps_its_changes_aside() {
    let dir = with_boards("removed-stop", &["plan"]);
    let mut run = Run::start(&dir);
    let mut anna = run.join("Anna", &ticket(&dir, "plan", Role::Edit));
    assert!(anna.put(boxed("unwritten", 0.0), run.net.now()));
    run.pass(50, &mut [&mut anna]);
    std::fs::remove_file(dir.board("plan")).unwrap();
    run.stop();
    assert!(!dir.board("plan").exists());
    assert!(has(&on_disk(&kept(&dir)[0]), "unwritten"));
}

#[test]
fn changes_of_a_removed_board_that_cannot_be_kept_are_tried_again_and_reported_at_the_end() {
    for repaired in [true, false] {
        let dir = with_boards(&format!("unkept-{repaired}"), &["plan"]);
        let mut run = Run::start(&dir);
        // a file where the folder of the kept changes goes: nothing can be written there
        std::fs::write(dir.0.join(KEPT_DIR), "in the way").unwrap();
        let mut anna = run.join("Anna", &ticket(&dir, "plan", Role::Edit));
        assert!(anna.put(boxed("held", 0.0), run.net.now()));
        run.pass(50, &mut [&mut anna]);
        std::fs::remove_file(dir.board("plan")).unwrap();
        run.pass(3 * SCAN_MS, &mut [&mut anna]);
        assert!(told_to_leave(&anna));
        assert_eq!(run.said("[plan] ERROR: its unsaved changes cannot be written"), 1, "{:?}", run.log);
        assert!(!dir.board("plan").exists());
        if repaired {
            std::fs::remove_file(dir.0.join(KEPT_DIR)).unwrap();
            run.pass(SCAN_MS, &mut []);
            assert!(has(&on_disk(&kept(&dir)[0]), "held"), "{:?}", run.log);
            run.stop();
        } else {
            let (_, result) = run.server.shutdown(run.net.now());
            assert!(result.unwrap_err().to_string().contains("[plan]"));
        }
    }
}

#[test]
fn a_renamed_board_gets_new_links() {
    let dir = with_boards("renamed", &["plan"]);
    let mut run = Run::start(&dir);
    let old = ticket(&dir, "plan", Role::Edit);
    std::fs::rename(dir.board("plan"), dir.board("Plan B")).unwrap();
    run.pass(SCAN_MS, &mut []);
    assert_eq!(run.ids(), ["Plan B"]);
    assert_ne!(ticket(&dir, "Plan B", Role::Edit).key, old.key);
    let stale = run.join("Stale", &old);
    assert!(!stale.client.has_snapshot());
}

#[test]
fn a_board_changed_by_another_program_is_saved_beside_and_that_file_is_no_board() {
    let dir = with_boards("foreign-folder", &["plan"]);
    let mut run = Run::start(&dir);
    let mut anna = run.join("Anna", &ticket(&dir, "plan", Role::Edit));
    let mut theirs = on_disk(&dir.board("plan"));
    theirs.pages[0].objects.push(boxed("theirs", 0.0));
    serial::save(&theirs, &dir.board("plan")).unwrap();
    assert!(anna.put(boxed("ours", 200.0), run.net.now()));
    run.pass(QUIET_MS + 3 * SCAN_MS, &mut [&mut anna]);
    let kept = on_disk(&dir.board("plan"));
    assert!(has(&kept, "theirs") && !has(&kept, "ours"));
    let aside = std::fs::read_dir(&dir.0)
        .unwrap()
        .map(|e| e.unwrap().path())
        .find(|p| p.extension().is_some_and(|e| e == "inkboard") && p.to_string_lossy().contains("plan.conflict-"))
        .expect("written beside");
    assert!(has(&on_disk(&aside), "ours"));
    assert_eq!(run.ids(), ["plan"], "{:?}", run.log);
    assert!(!beside(&aside, ".serve").exists() && !beside(&aside, ".links").exists());
}

#[test]
fn a_state_file_of_a_board_served_alone_is_not_taken_over() {
    let dir = with_boards("alone", &["plan", "free"]);
    let serve = beside(&dir.board("plan"), ".serve");
    State::fresh().unwrap().save(&serve).unwrap();
    let before = read(&serve);
    let mut run = Run::start(&dir);
    run.pass(3 * SCAN_MS, &mut []);
    assert_eq!(run.ids(), ["free"]);
    assert_eq!(run.said("[plan] not served"), 1, "{:?}", run.log);
    assert_eq!(run.said("delete it to make new links"), 1, "{:?}", run.log);
    assert_eq!(read(&serve), before);
    assert!(!beside(&dir.board("plan"), ".links").exists());
    std::fs::remove_file(&serve).unwrap();
    run.pass(SCAN_MS, &mut []);
    assert_eq!(run.ids(), ["free", "plan"]);
}

/// Notes what the board files held when the network was released.
struct Watching {
    inner: SimTransport,
    boards: Vec<PathBuf>,
    held_at_release: Arc<Mutex<Vec<Document>>>,
}

impl HostTransport for Watching {
    fn accept(&mut self) -> Option<Box<dyn Connection>> {
        Transport::accept(&mut self.inner).map(|c| Box::new(c) as Box<dyn Connection>)
    }
    fn release(self: Box<Self>) {
        *self.held_at_release.lock().unwrap() = self.boards.iter().map(|b| on_disk(b)).collect();
    }
}

#[test]
fn stopping_writes_every_board_before_the_network_is_released() {
    let dir = with_boards("order", &["a", "b"]);
    let net = SimNet::new(3, NetConfig::ideal());
    let held = Arc::new(Mutex::new(Vec::new()));
    let listener = Watching { inner: net.transport(HOST_ID), boards: vec![dir.board("a"), dir.board("b")], held_at_release: held.clone() };
    let (server, log) = FolderServer::start(Folder::open(&dir.0).unwrap(), options(), Box::new(listener), net.now()).unwrap();
    let mut run = Run { net, server, log };
    let mut anna = run.join("Anna", &ticket(&dir, "a", Role::Edit));
    let mut bob = run.join("Bob", &ticket(&dir, "b", Role::Edit));
    assert!(anna.put(boxed("last-a", 0.0), run.net.now()));
    assert!(bob.put(boxed("last-b", 0.0), run.net.now()));
    run.pass(50, &mut [&mut anna, &mut bob]);
    let net = run.net.clone();
    run.stop();
    {
        let held = held.lock().unwrap();
        assert!(has(&held[0], "last-a") && has(&held[1], "last-b"));
    }
    for _ in 0..10 {
        net.advance(10);
        anna.pump(net.now());
        bob.pump(net.now());
    }
    assert!(told_to_leave(&anna) && told_to_leave(&bob));
}

#[test]
fn after_a_restart_every_link_still_opens_its_board_and_numbers_go_up() {
    let dir = with_boards("again", &["a", "b"]);
    let mut run = Run::start(&dir);
    let links: Vec<Ticket> = ["a", "b"].iter().flat_map(|id| [ticket(&dir, id, Role::Edit), ticket(&dir, id, Role::View)]).collect();
    let identity = ServerState::load_or_fresh(&dir.0.join(SERVER_FILE)).unwrap().identity;
    let mut anna = run.join("Anna", &links[0]);
    let first = anna.client.participant().unwrap();
    assert!(anna.put(boxed("kept", 0.0), run.net.now()));
    run.pass(50, &mut [&mut anna]);
    let net = run.net.clone();
    run.stop();

    let mut run = Run::on(net, &dir, options());
    let after: Vec<Ticket> = ["a", "b"].iter().flat_map(|id| [ticket(&dir, id, Role::Edit), ticket(&dir, id, Role::View)]).collect();
    assert_eq!(after, links);
    assert_eq!(ServerState::load_or_fresh(&dir.0.join(SERVER_FILE)).unwrap().identity, identity);
    let bob = run.join("Bob", &links[0]);
    assert!(bob.has("kept"));
    assert!(bob.client.participant().unwrap().0 > first.0 + 1_000, "above every number of the first start");
}

#[test]
fn one_server_for_a_folder_and_one_for_a_board() {
    let dir = with_boards("locks", &["plan", "taken"]);
    // `serve <file>` holds one of the boards
    let alone = lock(&dir.board("taken")).unwrap();
    let mut run = Run::start(&dir);
    run.pass(3 * SCAN_MS, &mut []);
    assert_eq!(run.ids(), ["plan"]);
    assert_eq!(run.said("[taken] not served: another server is already serving"), 1, "{:?}", run.log);

    let second = Folder::open(&dir.0).unwrap_err();
    assert!(second.to_string().contains("already serving"), "{second}");
    assert!(lock(&dir.board("plan")).unwrap_err().to_string().contains("already serving"));

    drop(alone);
    run.pass(SCAN_MS, &mut []);
    assert_eq!(run.ids(), ["plan", "taken"]);
    run.stop();
    lock(&dir.board("plan")).unwrap();
    Folder::open(&dir.0).unwrap();
}

#[test]
fn a_folder_that_cannot_be_used_is_refused_and_nothing_is_made_again() {
    let dir = Dir::new("refused");
    assert!(Folder::open(&dir.0.join("missing")).is_err());
    assert!(!dir.0.join("missing").exists());
    make_board(&dir, "plan");
    assert!(Folder::open(&dir.board("plan")).is_err());
    for damaged in ["", "{", "{\"version\": 7}"] {
        std::fs::write(dir.0.join(SERVER_FILE), damaged).unwrap();
        assert!(Folder::open(&dir.0).is_err(), "{damaged}");
        assert_eq!(read(&dir.0.join(SERVER_FILE)), damaged);
    }
    std::fs::remove_file(dir.0.join(SERVER_FILE)).unwrap();
    std::fs::create_dir(dir.0.join(SERVER_FILE)).unwrap();
    assert!(Folder::open(&dir.0).is_err());
    std::fs::remove_dir(dir.0.join(SERVER_FILE)).unwrap();
    Folder::open(&dir.0).unwrap();
    let left: Vec<_> = std::fs::read_dir(&dir.0).unwrap().map(|e| e.unwrap().file_name()).filter(|n| n.to_string_lossy().contains("probe")).collect();
    assert!(left.is_empty(), "{left:?}");
}

#[test]
fn a_board_that_cannot_be_read_does_not_stop_the_others_nor_show_its_content() {
    let dir = with_boards("corrupt", &["good"]);
    let broken = [
        ("damaged", "not a board SECRETWORDS".to_owned()),
        ("other-format", r#"{"format":"SECRETWORDS","version":1,"document":{}}"#.to_owned()),
        ("wrong-type", r#"{"format":"inkboard","version":"SECRETWORDS","document":{}}"#.to_owned()),
        ("newer", r#"{"format":"inkboard","version":999,"document":{"name":"x","pages":[]}}"#.to_owned()),
    ];
    for (id, content) in &broken {
        std::fs::write(dir.board(id), content).unwrap();
    }
    let mut run = Run::start(&dir);
    for (n, (id, content)) in broken.iter().enumerate() {
        for attempt in 0..2 {
            let guest = run.join(&format!("g{n}-{attempt}"), &ticket(&dir, id, Role::Edit));
            assert!(!guest.client.has_snapshot() && !guest.conn.is_open(), "{id}");
        }
        assert_eq!(run.said(&format!("[{id}] ERROR: not served")), 1, "{:?}", run.log);
        assert_eq!(&read(&dir.board(id)), content, "left alone");
        assert_eq!(BoardState::load(&beside(&dir.board(id), ".serve"), id).unwrap().unwrap().starts, 0, "no numbers used");
    }
    assert_eq!(run.said("SECRETWORDS"), 0, "{:?}", run.log);
    assert_eq!(run.said("newer version (v999)"), 1, "{:?}", run.log);
    let good = run.join("Anna", &ticket(&dir, "good", Role::Edit));
    assert!(good.client.has_snapshot());
    // repaired, it is served to the next who comes
    make_board(&dir, "damaged");
    let late = run.join("Bob", &ticket(&dir, "damaged", Role::Edit));
    assert!(late.client.has_snapshot());
}

/// Makes the content of a file unreadable, so that the saver cannot look at it before writing. `None` where it cannot be done (a
/// user who may read anything).
struct Blocked {
    #[cfg(windows)]
    _held: std::fs::File,
    #[cfg(unix)]
    path: PathBuf,
}

impl Blocked {
    #[cfg(windows)]
    #[allow(clippy::unnecessary_wraps, reason = "elsewhere it cannot always be done")]
    fn new(path: &Path) -> Option<Self> {
        use std::os::windows::fs::OpenOptionsExt;
        Some(Self { _held: std::fs::OpenOptions::new().read(true).share_mode(0).open(path).unwrap() })
    }

    #[cfg(unix)]
    fn new(path: &Path) -> Option<Self> {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o000)).unwrap();
        let blocked = Self { path: path.to_owned() };
        std::fs::read(path).is_err().then_some(blocked)
    }
}

#[cfg(unix)]
impl Drop for Blocked {
    fn drop(&mut self) {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&self.path, std::fs::Permissions::from_mode(0o600));
    }
}

#[test]
fn a_board_that_cannot_be_saved_does_not_hold_the_others_and_the_stop_says_so() {
    for repaired in [true, false] {
        let dir = with_boards(&format!("unsaved-{repaired}"), &["a", "b"]);
        let mut run = Run::start(&dir);
        let mut anna = run.join("Anna", &ticket(&dir, "a", Role::Edit));
        let mut bob = run.join("Bob", &ticket(&dir, "b", Role::Edit));
        let Some(blocked) = Blocked::new(&dir.board("a")) else { return };
        assert!(anna.put(boxed("held", 0.0), run.net.now()));
        assert!(bob.put(boxed("fine", 0.0), run.net.now()));
        run.pass(4 * QUIET_MS, &mut [&mut anna, &mut bob]);
        assert_eq!(run.said("[a] ERROR"), 1, "{:?}", run.log);
        assert!(has(&on_disk(&dir.board("b")), "fine"));
        assert_eq!(run.ids(), ["a", "b"]);
        if repaired {
            drop(blocked);
            run.pass(2 * QUIET_MS, &mut [&mut anna, &mut bob]);
            assert!(has(&on_disk(&dir.board("a")), "held"), "{:?}", run.log);
            run.stop();
        } else {
            assert!(bob.put(boxed("last", 0.0), run.net.now()));
            run.pass(50, &mut [&mut anna, &mut bob]);
            let (_, result) = run.server.shutdown(run.net.now());
            assert!(result.unwrap_err().to_string().contains("[a]"));
            assert!(has(&on_disk(&dir.board("b")), "last"), "the others were written all the same");
        }
    }
}

#[test]
fn new_links_asked_at_start_renew_the_boards_named_only() {
    let dir = with_boards("revoke", &["a", "b"]);
    Run::start(&dir).stop();
    let state = |id: &str| read(&beside(&dir.board(id), ".serve"));
    let (a, b) = (state("a"), state("b"));
    let folder = Folder::open(&dir.0).unwrap();

    for wrong in [vec!["a".to_owned(), "nope".to_owned()], vec!["../a".to_owned()]] {
        assert!(folder.new_links(&Revoke::Boards(wrong)).is_err());
        assert_eq!((state("a"), state("b")), (a.clone(), b.clone()), "nothing is renewed when one cannot be");
    }
    let log = folder.new_links(&Revoke::Boards(vec!["a".to_owned()])).unwrap();
    assert!(state("a") != a && state("b") == b, "{log:?}");
    assert!(!beside(&dir.board("a"), ".links").exists(), "the old links are not left for the new ones");
    assert!(secrets(&state("a")).iter().all(|s| log.iter().all(|l| !l.contains(s))));

    // a board served alone keeps its file; a board removed meanwhile does not keep its former links
    make_board(&dir, "c");
    State::fresh().unwrap().save(&beside(&dir.board("c"), ".serve")).unwrap();
    let c = state("c");
    assert!(folder.new_links(&Revoke::Boards(vec!["c".to_owned()])).is_err());
    std::fs::remove_file(dir.board("b")).unwrap();
    let log = folder.new_links(&Revoke::All).unwrap();
    assert!(state("b") != b && state("c") == c, "{log:?}");
    assert!(log.iter().any(|l| l.starts_with("[c] ERROR")), "{log:?}");
}

#[test]
fn the_registry_lists_creates_and_renews_links_without_stopping() {
    let dir = with_boards("registry", &["plan"]);
    let mut run = Run::start(&dir);
    let mut log = Vec::new();
    let unloaded = BoardInfo { id: "plan".to_owned(), name: None, guests: 0, loaded: false };
    assert_eq!(run.server.handle(Request::List, &mut log).unwrap(), Reply::Boards(vec![unloaded]));

    assert_eq!(run.server.handle(Request::Create("Mon sch\u{e9}ma".to_owned()), &mut log).unwrap(), Reply::Done);
    assert_eq!(run.ids(), ["Mon sch\u{e9}ma", "plan"]);
    assert_eq!(on_disk(&dir.board("Mon sch\u{e9}ma")).name, "Mon sch\u{e9}ma");
    for refused in ["Mon sch\u{e9}ma", "PLAN", "../up", "CON", ".hidden", ""] {
        assert!(run.server.handle(Request::Create(refused.to_owned()), &mut log).is_err(), "{refused:?}");
    }
    assert!(run.server.handle(Request::NewLinks("nope".to_owned()), &mut log).is_err());
    assert_eq!(run.ids(), ["Mon sch\u{e9}ma", "plan"]);

    let old = ticket(&dir, "plan", Role::Edit);
    let mut anna = run.join("Anna", &old);
    let info = &run.server.boards()[1];
    assert_eq!((info.name.as_deref(), info.guests, info.loaded), (Some("plan"), 1, true));
    run.server.handle(Request::NewLinks("plan".to_owned()), &mut log).unwrap();
    let new = ticket(&dir, "plan", Role::Edit);
    assert_ne!(new.key, old.key);
    let stale = run.join("Stale", &old);
    assert!(!stale.client.has_snapshot());
    let mut bob = run.join("Bob", &new);
    assert!(bob.client.has_snapshot());

    // a guest already in comes back with the former key: the router knows the revoked ones
    anna.lose_connection();
    assert!(bob.put(boxed("meanwhile", 0.0), run.net.now()));
    run.pass(100, &mut [&mut bob]);
    anna.reconnect(&run.net, "Anna");
    run.pass(200, &mut [&mut anna, &mut bob]);
    assert!(anna.has("meanwhile"), "{:?}", anna.events);

    // a board nobody opened yet
    let before = ticket(&dir, "Mon sch\u{e9}ma", Role::Edit);
    run.server.handle(Request::NewLinks("Mon sch\u{e9}ma".to_owned()), &mut log).unwrap();
    let stale = run.join("Stale 2", &before);
    assert!(!stale.client.has_snapshot());
    let carl = run.join("Carl", &ticket(&dir, "Mon sch\u{e9}ma", Role::Edit));
    assert!(carl.client.has_snapshot());

    // a new board of a removed name does not let the former guests in
    let removed = ticket(&dir, "Mon sch\u{e9}ma", Role::Edit);
    std::fs::remove_file(dir.board("Mon sch\u{e9}ma")).unwrap();
    run.pass(SCAN_MS, &mut [&mut anna, &mut bob]);
    run.server.handle(Request::Create("Mon sch\u{e9}ma".to_owned()), &mut log).unwrap();
    assert_ne!(ticket(&dir, "Mon sch\u{e9}ma", Role::Edit).key, removed.key);
    assert!(secrets(&read(&beside(&dir.board("plan"), ".serve"))).iter().all(|s| log.iter().all(|l| !l.contains(s))));
}

/* ------------------------------------------------------------------------------------------------------------------ program */

/// Runs the program and returns what it said on its error output; it must fail. Every call here stops before the network is opened:
/// the relay given last is not one, should the check under test let it through.
fn refused(args: &[&std::ffi::OsStr]) -> String {
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_inkboard-server")).arg("serve").args(args).args(["--relay", "not-a-url"]).output().unwrap();
    assert!(!out.status.success(), "{args:?}");
    assert!(out.stdout.is_empty(), "{args:?}: no link is printed");
    String::from_utf8_lossy(&out.stderr).into_owned()
}

macro_rules! refused {
    ($($arg:expr),*) => {
        refused(&[$(AsRef::<std::ffi::OsStr>::as_ref(&$arg)),*])
    };
}

#[test]
fn the_program_serves_a_folder_given_a_folder_and_renews_the_links_asked() {
    let dir = with_boards("program", &["plan", "other"]);
    Run::start(&dir).stop();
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

/* ----------------------------------------------------------------------------------------------------------------- absence */

const MINUTE: u64 = 60_000;

/// A time of day that follows the simulated network, and can be set backwards or forwards at will.
struct Wall {
    net: SimNet,
    offset: Rc<Cell<i64>>,
}

impl Wall {
    fn new() -> Self {
        Self { net: SimNet::new(3, NetConfig::ideal()), offset: Rc::default() }
    }

    /// Moves the time of day alone, in seconds: time passing while the server is stopped, or a clock being set.
    fn jump(&self, seconds: i64) {
        self.offset.set(self.offset.get() + seconds);
    }

    fn serve(&self, dir: &Dir) -> Run {
        self.serve_with(dir, options())
    }

    fn serve_with(&self, dir: &Dir, options: FolderOptions) -> Run {
        let (net, offset) = (self.net.clone(), self.offset.clone());
        let wall = WallClock::new(move || (1_800_000_000 + net.now() / 1_000).checked_add_signed(offset.get()).unwrap());
        Run::on(self.net.clone(), dir, FolderOptions { wall, ..options })
    }
}

impl Run {
    /// `ms` of virtual time with nobody connected, in big steps.
    fn wait(&mut self, ms: u64) {
        for _ in 0..ms.div_ceil(500) {
            self.net.advance(500);
            self.log.extend(self.server.step(self.net.now()));
        }
    }
}

/// Whether the state and links files of `plan` are there.
fn links_stand(dir: &Dir) -> bool {
    let state = beside(&dir.board("plan"), ".serve").exists();
    assert_eq!(state, beside(&dir.board("plan"), ".links").exists(), "both go together");
    state
}

#[test]
fn a_board_back_before_five_minutes_keeps_its_links() {
    let dir = with_boards("gone-back", &["plan"]);
    let mut run = Wall::new().serve(&dir);
    let link = ticket(&dir, "plan", Role::Edit);
    let board = std::fs::read(dir.board("plan")).unwrap();
    // absences do not add up
    for _ in 0..3 {
        std::fs::remove_file(dir.board("plan")).unwrap();
        run.wait(4 * MINUTE);
        assert!(links_stand(&dir));
        std::fs::write(dir.board("plan"), &board).unwrap();
        run.wait(SCAN_MS);
        assert_eq!(run.ids(), ["plan"]);
        assert_eq!(ticket(&dir, "plan", Role::Edit), link);
        run.wait(2 * MINUTE);
    }
    assert!(!read(&beside(&dir.board("plan"), ".serve")).contains("missing_since"));
    let anna = run.join("Anna", &link);
    assert!(anna.client.has_snapshot());
}

#[test]
fn a_board_gone_for_five_minutes_loses_its_links() {
    let dir = with_boards("gone-long", &["plan"]);
    let mut run = Wall::new().serve(&dir);
    let link = ticket(&dir, "plan", Role::Edit);
    let stored = read(&beside(&dir.board("plan"), ".serve"));
    std::fs::remove_file(dir.board("plan")).unwrap();
    run.wait(ABSENCE_MS - 10_000);
    assert!(links_stand(&dir), "{:?}", run.log);
    run.wait(20_000);
    assert!(!links_stand(&dir), "{:?}", run.log);
    run.wait(2 * ABSENCE_MS);
    assert_eq!(run.said("[plan] gone for 5 minutes: its former links are ended"), 1, "{:?}", run.log);
    assert!(secrets(&stored).iter().all(|s| run.said(s) == 0));
    assert_eq!(run.said("inkboard://"), 0);

    make_board(&dir, "plan");
    run.wait(SCAN_MS);
    assert_ne!(ticket(&dir, "plan", Role::Edit).key, link.key);
    let stale = run.join("Stale", &link);
    assert!(!stale.client.has_snapshot());
}

#[test]
fn restarting_neither_restarts_nor_skips_the_delay() {
    let dir = with_boards("gone-restart", &["plan"]);
    let wall = Wall::new();
    let mut run = wall.serve(&dir);
    std::fs::remove_file(dir.board("plan")).unwrap();
    run.wait(3 * MINUTE);
    run.stop();
    wall.jump(60);
    let mut run = wall.serve(&dir);
    run.wait(MINUTE / 2);
    assert!(links_stand(&dir), "four minutes and a half: {:?}", run.log);
    run.wait(MINUTE);
    assert!(!links_stand(&dir), "{:?}", run.log);

    // removed while the server was stopped: counted from the next start, across as many restarts as there are
    make_board(&dir, "plan");
    run.wait(SCAN_MS);
    run.stop();
    std::fs::remove_file(dir.board("plan")).unwrap();
    wall.jump(3_600);
    let run = wall.serve(&dir);
    assert!(links_stand(&dir), "not seen missing before: {:?}", run.log);
    assert!(read(&beside(&dir.board("plan"), ".serve")).contains("missing_since"));
    run.stop();
    for _ in 0..2 {
        wall.jump(120);
        let run = wall.serve(&dir);
        assert!(links_stand(&dir));
        run.stop();
    }
    wall.jump(120);
    let mut run = wall.serve(&dir);
    assert!(links_stand(&dir), "{:?}", run.log);
    // six minutes in all: only the minute this run has to see for itself is left
    run.wait(MINUTE + 2 * SCAN_MS);
    assert!(!links_stand(&dir), "{:?}", run.log);
    assert_eq!(run.said("former links are ended"), 1);
}

/// The limit: what happens while the server is stopped cannot be seen.
#[test]
fn a_board_back_when_the_server_starts_keeps_its_links_however_long_it_was_stopped() {
    let dir = with_boards("gone-stopped", &["plan"]);
    let wall = Wall::new();
    let mut run = wall.serve(&dir);
    let link = ticket(&dir, "plan", Role::Edit);
    std::fs::remove_file(dir.board("plan")).unwrap();
    run.wait(MINUTE);
    run.stop();
    make_board(&dir, "plan");
    wall.jump(86_400);
    let mut run = wall.serve(&dir);
    assert_eq!(ticket(&dir, "plan", Role::Edit), link);
    assert!(!read(&beside(&dir.board("plan"), ".serve")).contains("missing_since"));
    // and the next absence is counted from nothing
    std::fs::remove_file(dir.board("plan")).unwrap();
    run.wait(4 * MINUTE);
    assert!(links_stand(&dir), "{:?}", run.log);
}

#[test]
fn a_clock_that_is_set_does_not_end_links_early() {
    for (name, jump) in [("backwards", -86_400), ("forwards", 86_400)] {
        let dir = with_boards(&format!("gone-clock-{name}"), &["plan"]);
        let wall = Wall::new();
        let mut run = wall.serve(&dir);
        std::fs::remove_file(dir.board("plan")).unwrap();
        run.wait(2 * MINUTE);
        // while the server runs, only its own count of time matters
        wall.jump(jump);
        run.wait(2 * MINUTE);
        assert!(links_stand(&dir), "{name}: {:?}", run.log);
        run.wait(MINUTE + 2 * SCAN_MS);
        assert!(!links_stand(&dir), "{name}: {:?}", run.log);
    }

    // set back while the server was stopped: nothing is known of the time passed, and none is invented
    let dir = with_boards("gone-clock-restart", &["plan"]);
    let wall = Wall::new();
    let mut run = wall.serve(&dir);
    std::fs::remove_file(dir.board("plan")).unwrap();
    run.wait(2 * MINUTE);
    run.stop();
    wall.jump(-86_400);
    let mut run = wall.serve(&dir);
    run.wait(4 * MINUTE);
    assert!(links_stand(&dir), "{:?}", run.log);
    run.wait(MINUTE + 2 * SCAN_MS);
    assert!(!links_stand(&dir), "{:?}", run.log);
}

#[test]
fn only_state_files_of_the_folder_for_boards_that_are_gone_are_removed() {
    let dir = with_boards("gone-others", &["a", "b"]);
    let wall = Wall::new();
    wall.serve(&dir).stop();
    // a board served alone that is gone, and a file copied under a name it was not made for
    State::fresh().unwrap().save(&beside(&dir.board("alone"), ".serve")).unwrap();
    BoardState::fresh("elsewhere").unwrap().save(&beside(&dir.board("copied"), ".serve")).unwrap();
    // `b` is there but not served, for want of a place
    let mut run = wall.serve_with(&dir, FolderOptions { max_boards: 1, ..options() });
    run.wait(2 * ABSENCE_MS);
    for id in ["a", "b", "alone", "copied"] {
        assert!(beside(&dir.board(id), ".serve").exists(), "{id}: {:?}", run.log);
    }
    assert_eq!(run.said("former links are ended"), 0);
}

/* ------------------------------------------------------------------------------------------------------- routing, bounded */

/// The largest first frame a client of this version sends: the longest name it allows, four bytes a character, asking for its place
/// back, with numbers as long as they get. The bound leaves room above it, and not much more: every stranger's frame is tried against
/// every key.
#[test]
fn the_bound_on_a_first_frame_is_measured_against_the_largest_hello() {
    let name = "\u{1D54F}".repeat(NAME_MAX);
    assert_eq!(clean_name(&name).as_deref(), Some(name.as_str()), "a name a client may send");
    assert_eq!(name.len(), 4 * NAME_MAX);
    let key = some_keys(1).view;
    let hello = Message::Hello(Hello {
        proto: u32::MAX,
        join_proof: join_proof(&key, &name, Role::View),
        name: name.clone(),
        role_requested: Role::View,
        resume: Some(Resume { participant: ParticipantId(u32::MAX), last_seq: u64::MAX }),
    });
    let mut chan = SecureChannel::new(FrameCipher::new(&key, Side::Guest), Box::new(JsonCodec), Box::new(SeededEntropy::new(5)), 1 << 22);
    let largest = chan.seal(&hello).unwrap().len();
    assert!((300..500).contains(&largest), "{largest}");
    assert!(MAX_FIRST_FRAME >= 4 * largest, "a safe margin above {largest}");
    const { assert!(MAX_FIRST_FRAME <= 2 << 10, "and no more than that needs") };

    // such a guest is routed, when it joins and when it comes back
    let dir = with_boards("longest", &["plan"]);
    let mut run = Run::start(&dir);
    let mut guest = run.join(&name, &ticket(&dir, "plan", Role::Edit));
    assert!(guest.client.has_snapshot());
    guest.lose_connection();
    guest.reconnect(&run.net, &name);
    assert!(guest.put(boxed("back", 0.0), run.net.now()));
    run.pass(200, &mut [&mut guest]);
    assert!(run.log.iter().any(|l| l.contains("joined")) && guest.conn.is_open(), "{:?}", run.log);
}

#[test]
fn a_flood_of_first_frames_is_looked_at_a_few_at_a_time_and_nobody_is_forgotten() {
    let net = SimNet::new(1, NetConfig::ideal());
    let mut router = Router::new(Box::new(net.transport(HOST_ID)));
    let keys = [some_keys(1)];
    let wrong = sealed(&ticket_of(&some_keys(2), Role::Edit), b"hello");
    let strangers: Vec<SimConn> = (0..100)
        .map(|n| {
            let mut stranger = net.transport(&format!("s{n}")).connect(HOST_ID).unwrap();
            stranger.send(&wrong).unwrap();
            stranger
        })
        .collect();
    let mut honest = net.transport("honest").connect(HOST_ID).unwrap();
    honest.send(&sealed(&ticket_of(&keys[0], Role::Edit), b"hello")).unwrap();

    let (mut got_in, mut polls) = (0, 0);
    while got_in == 0 && polls < 10 {
        let mut asked = 0;
        got_in += router.poll(net.now(), owner(&keys, &mut asked)).len();
        assert!(asked <= MAX_TRIES_PER_POLL, "{asked} frames tried in one poll");
        // what has not had its turn is not taken for silent, however long that lasts
        net.advance(FIRST_FRAME_MS);
        polls += 1;
    }
    assert_eq!(got_in, 1);
    assert!(strangers.iter().all(|s| !s.is_open()));
}

/// Writes `content` and gives the file the modification time `modified`.
fn write_dated(path: &Path, content: &str, modified: SystemTime) {
    std::fs::write(path, content).unwrap();
    std::fs::File::options().write(true).open(path).unwrap().set_modified(modified).unwrap();
}

/// A board that could not be read is not read again for every guest who comes, only once its file changes.
#[test]
fn a_board_that_failed_to_load_is_read_again_only_when_its_file_changes() {
    let newer = r#"{"format":"inkboard","version":999,"document":{"name":"x","pages":[]}}"#;
    for (name, broken) in [("damaged", None), ("newer", Some(newer))] {
        let dir = Dir::new(&format!("reread-{name}"));
        let good = serial::to_json(&Document::new("plan"), false);
        // as long as the good one, padded with blanks where that is shorter
        let length = good.len().max(newer.len());
        let good = format!("{good:<length$}");
        let broken = broken.map_or_else(|| "x".repeat(length), |text| format!("{text:<length$}"));
        let then = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
        write_dated(&dir.board("plan"), &broken, then);

        let mut run = Run::start(&dir);
        let link = ticket(&dir, "plan", Role::Edit);
        let first = run.join("First", &link);
        assert!(!first.client.has_snapshot());
        // same size, same date: whatever it holds now, it is not looked at
        write_dated(&dir.board("plan"), &good, then);
        let second = run.join("Second", &link);
        assert!(!second.client.has_snapshot() && !second.conn.is_open(), "{name}: read again for a guest");
        assert_eq!(run.said("[plan] ERROR: not served"), 1, "{name}: {:?}", run.log);

        write_dated(&dir.board("plan"), &good, then + Duration::from_secs(1));
        let third = run.join("Third", &link);
        assert!(third.client.has_snapshot(), "{name}: {:?}", run.log);
    }
}

/// The same for a change of size alone.
#[test]
fn a_change_of_size_alone_has_a_failed_board_read_again() {
    let dir = Dir::new("reread-size");
    let then = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
    write_dated(&dir.board("plan"), "x", then);
    let mut run = Run::start(&dir);
    let link = ticket(&dir, "plan", Role::Edit);
    assert!(!run.join("First", &link).client.has_snapshot());
    write_dated(&dir.board("plan"), &serial::to_json(&Document::new("plan"), false), then);
    assert!(run.join("Second", &link).client.has_snapshot(), "{:?}", run.log);
}

/// Writing a large board takes a while: whether it may still replace the file is asked at the last moment, once the content is on
/// disk.
#[test]
fn a_board_removed_while_its_new_content_is_written_is_not_brought_back() {
    let dir = with_boards("late-removal", &["plan"]);
    let board = dir.board("plan");
    let temporary = || std::fs::read_dir(&dir.0).unwrap().filter(|e| e.as_ref().is_ok_and(|e| e.path().extension().is_some_and(|x| x == "tmp"))).count();
    let written = write_board_if(&Document::new("new"), &board, || {
        assert_eq!(temporary(), 1, "the content is ready");
        std::fs::remove_file(&board).unwrap();
        board.is_file()
    });
    assert_eq!(written.unwrap(), None);
    assert!(!board.exists());
    assert_eq!(temporary(), 0, "nothing is left behind");

    assert!(write_board_if(&Document::new("new"), &board, || true).unwrap().is_some());
    assert_eq!(on_disk(&board).name, "new");
}

#[test]
fn a_links_file_that_cannot_be_removed_is_said_plainly() {
    let dir = with_boards("gone-links", &["plan"]);
    let mut run = Wall::new().serve(&dir);
    std::fs::remove_file(dir.board("plan")).unwrap();
    run.wait(MINUTE);
    let links = beside(&dir.board("plan"), ".links");
    std::fs::remove_file(&links).unwrap();
    std::fs::create_dir(&links).unwrap();
    run.wait(ABSENCE_MS);
    assert!(!beside(&dir.board("plan"), ".serve").exists());
    assert_eq!(run.said("former links are ended"), 1, "{:?}", run.log);
    assert_eq!(run.said("[plan] ERROR: cannot remove"), 1, "{:?}", run.log);
    // nothing tries again: it must not be promised
    assert_eq!(run.said("try again"), 0, "{:?}", run.log);
}

/// A state file that cannot be read for a moment (held by another program, half copied) leaves the count as it was.
#[test]
fn a_state_file_unreadable_for_a_moment_does_not_change_the_delay() {
    for way in ["held", "half written"] {
        let dir = with_boards(&format!("gone-unreadable-{}", way.len()), &["plan"]);
        let wall = Wall::new();
        let mut run = wall.serve(&dir);
        std::fs::remove_file(dir.board("plan")).unwrap();
        run.wait(MINUTE);
        // counted again from the time of day, the delay would be over
        wall.jump(86_400);
        let serve = beside(&dir.board("plan"), ".serve");
        let content = read(&serve);
        if way == "held" {
            let Some(blocked) = Blocked::new(&serve) else { continue };
            run.wait(2 * SCAN_MS);
            drop(blocked);
        } else {
            std::fs::write(&serve, &content[..content.len() / 2]).unwrap();
            run.wait(2 * SCAN_MS);
            std::fs::write(&serve, &content).unwrap();
        }
        run.wait(2 * MINUTE);
        assert!(links_stand(&dir), "{way}: {:?}", run.log);
        run.wait(2 * MINUTE);
        assert!(!links_stand(&dir), "{way}: {:?}", run.log);
    }
}

/// A clock moved forward while the server was stopped looks like a long absence: it is never enough on its own.
#[test]
fn time_counted_from_before_a_start_never_ends_links_without_a_minute_of_its_own() {
    let dir = with_boards("gone-forward", &["plan"]);
    let wall = Wall::new();
    let mut run = wall.serve(&dir);
    std::fs::remove_file(dir.board("plan")).unwrap();
    run.wait(MINUTE / 2);
    run.stop();
    wall.jump(86_400);
    let mut run = wall.serve(&dir);
    assert!(links_stand(&dir), "{:?}", run.log);
    run.wait(MINUTE - 2 * SCAN_MS);
    assert!(links_stand(&dir), "{:?}", run.log);
    run.wait(4 * SCAN_MS);
    assert!(!links_stand(&dir), "{:?}", run.log);
}

/// The line of a state file that says since when the board is missing.
fn recorded(serve: &Path) -> Option<String> {
    read(serve).lines().find(|line| line.contains("missing_since")).map(str::to_owned)
}

/// The record of an absence could not be cleared when the board came back: it must not count for the next absence.
#[test]
fn a_record_that_could_not_be_cleared_does_not_count_for_the_next_absence() {
    for served in [true, false] {
        let dir = with_boards(&format!("gone-stale-{served}"), &["a", "plan"]);
        let wall = Wall::new();
        wall.serve(&dir).stop();
        // `plan` is not served for want of a place in the second case
        let mut run = wall.serve_with(&dir, FolderOptions { max_boards: if served { 2 } else { 1 }, ..options() });
        let board = std::fs::read(dir.board("plan")).unwrap();
        std::fs::remove_file(dir.board("plan")).unwrap();
        run.wait(MINUTE);
        let serve = beside(&dir.board("plan"), ".serve");
        assert!(read(&serve).contains("missing_since"));
        // a folder where the temporary file goes: the state can be read, not written
        let in_the_way = beside(&serve, ".tmp");
        std::fs::create_dir(&in_the_way).unwrap();
        std::fs::write(dir.board("plan"), &board).unwrap();
        run.wait(10 * MINUTE);
        assert!(read(&serve).contains("missing_since"), "served {served}: the old record is still there");
        std::fs::remove_file(dir.board("plan")).unwrap();
        run.wait(4 * MINUTE);
        assert!(links_stand(&dir), "served {served}: {:?}", run.log);
        // once the state can be written, the record is that of this absence
        let stale = recorded(&serve);
        std::fs::remove_dir(&in_the_way).unwrap();
        run.wait(SCAN_MS);
        assert_ne!(recorded(&serve), stale, "served {served}");
        assert!(links_stand(&dir), "served {served}: {:?}", run.log);
        run.wait(2 * MINUTE);
        assert!(!links_stand(&dir), "served {served}: {:?}", run.log);
    }
}
