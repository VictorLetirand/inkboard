//! Every board of a folder from one server, on the simulated network with a virtual clock: nothing leaves the machine and no test
//! measures a duration.

use inkboard_core::editor::Editor;
use inkboard_core::model::Document;
use inkboard_host::{HostConfig, HostKeys, SessionHost};
use inkboard_server::folder::{BadId, MAX_ID_CHARS, check_id, fold_id};
use inkboard_server::router::{FIRST_FRAME_MS, Inbox, MAX_FIRST_FRAME, MAX_WAITING, MAX_WAITING_PER_PEER, Router, WAITING_GRACE_MS};
use inkboard_server::state::{BoardState, ServerState, State, beside};
use inkboard_session::crypto::{FrameCipher, SecureChannel, SeededEntropy, Side, Ticket, join_proof};
use inkboard_session::proto::Role;
use inkboard_session::sim::{NetConfig, SimConn, SimNet};
use inkboard_session::transport::{Connection, Transport};
use inkboard_session::{Client, ClientConfig, ClientEvent, JsonCodec};
use std::path::PathBuf;

const HOST_ID: &str = "host";

/// A folder of its own for one test, removed at the end.
struct Folder(PathBuf);

impl Folder {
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

impl Drop for Folder {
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
    for id in ["plan", "Mon schéma", "Plan (v2)", "été 2026", "a..b", "CONSOLE", "com10", "Mon CON", "日本", &"é".repeat(MAX_ID_CHARS)] {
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
    assert_eq!(fold_id("Mon Schéma"), fold_id("mon SCHÉMA"));
    assert_ne!(fold_id("plan"), fold_id("plans"));
}

#[test]
fn a_board_of_a_folder_keeps_two_keys_and_a_count_and_never_shows_them() {
    let dir = Folder::new("board-state");
    let path = beside(&dir.board("plan"), ".serve");
    assert_eq!(BoardState::load(&path).unwrap(), None);
    let mut state = BoardState::fresh().unwrap();
    let first = state.next_start().unwrap();
    assert!(state.next_start().unwrap() > first);
    state.save(&path).unwrap();
    assert_eq!(BoardState::load(&path).unwrap(), Some(state.clone()));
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
        let error = format!("{:#}", BoardState::load(&path).unwrap_err());
        assert!(secrets.iter().all(|s| !error.contains(s)), "{error}");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), damaged, "left as it was");
    }
}

#[test]
fn neither_mode_takes_over_the_state_of_the_other() {
    let dir = Folder::new("versions");
    let path = beside(&dir.board("plan"), ".serve");

    State::fresh().unwrap().save(&path).unwrap();
    let alone = std::fs::read_to_string(&path).unwrap();
    let error = format!("{:#}", BoardState::load(&path).unwrap_err());
    assert!(error.contains("serve <file>") && error.contains("delete it"), "{error}");
    assert!(secrets(&alone).iter().all(|s| !error.contains(s)), "{error}");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), alone, "left as it was");

    BoardState::fresh().unwrap().save(&path).unwrap();
    let folded = std::fs::read_to_string(&path).unwrap();
    let error = format!("{:#}", State::load_or_fresh(&path).unwrap_err());
    assert!(error.contains("served folder"), "{error}");
    assert!(secrets(&folded).iter().all(|s| !error.contains(s)), "{error}");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), folded, "left as it was");
}

#[test]
fn the_identity_of_a_folder_is_kept_never_shown_and_never_replaced_when_damaged() {
    let dir = Folder::new("server-state");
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

    let full = net.transport("one more").connect(HOST_ID).unwrap();
    router.poll(net.now(), nobody);
    assert!(!full.is_open(), "the others have not had their moment yet");

    // a guest whose frame is already there needs no place
    let keys = [some_keys(1)];
    let mut ready = net.transport("ready").connect(HOST_ID).unwrap();
    ready.send(&sealed(&ticket_of(&keys[0], Role::Edit), b"hello")).unwrap();
    assert_eq!(router.poll(net.now(), owner(&keys, &mut 0)).len(), 1);

    net.advance(WAITING_GRACE_MS);
    let later = net.transport("later").connect(HOST_ID).unwrap();
    router.poll(net.now(), nobody);
    assert!(later.is_open() && !one[0].is_open(), "the oldest made room");
    assert_eq!(router.waiting(), MAX_WAITING);

    router.release();
    assert!(!later.is_open());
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
