//! A served board on the simulated network, with a virtual clock: nothing leaves the machine and no test measures a duration.

use inkboard_core::geom::Frame;
use inkboard_core::model::{Document, ImageObj, Kind, Object};
use inkboard_core::style::Style;
use inkboard_core::{BoxGeom, Label, serial};
use inkboard_host::{HostAddress, HostTransport};
use inkboard_server::save::{MAX_WAIT_MS, QUIET_MS};
use inkboard_server::state::{State, beside, lock};
use inkboard_server::{Options, Server, open_board, without_direct_addresses};
use inkboard_session::assets::{chunks, hash_hex};
use inkboard_session::crypto::{FrameCipher, Link, SecureChannel, SeededEntropy, Side, Ticket, join_proof};
use inkboard_session::proto::{ByeReason, Message, Role};
use inkboard_session::sim::{NetConfig, SimConn, SimNet};
use inkboard_session::transport::{Connection, Transport};
use inkboard_session::{Client, ClientConfig, ClientEvent, JsonCodec, WireOp};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

const HOST_ID: &str = "host";

/// A folder of its own for one test, removed at the end.
struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("inkboard-server-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
    fn board(&self) -> PathBuf {
        self.0.join("plan.inkboard")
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

struct Run {
    net: SimNet,
    server: Server,
    log: Vec<String>,
}

fn start_on(net: SimNet, board: &Path, state: &mut State) -> Run {
    let opened = open_board(board, true).unwrap();
    let first_participant = state.next_start().unwrap();
    let options = Options { name: "Server".to_owned(), max_guests: 3, keys: state.keys.clone(), first_participant, entropy_seed: Some(11) };
    let server = Server::start(board.to_path_buf(), opened, options, Box::new(net.transport(HOST_ID))).unwrap();
    Run { net, server, log: Vec::new() }
}

fn start(board: &Path, state: &mut State) -> Run {
    start_on(SimNet::new(3, NetConfig::ideal()), board, state)
}

impl Run {
    fn ticket(&self, role: Role) -> Ticket {
        let addr = HostAddress { host: HOST_ID.to_owned(), relays: Vec::new() };
        Link::parse(&self.server.host().link(role, &addr).unwrap()).unwrap().ticket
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

    fn join(&mut self, name: &str, role: Role) -> Guest {
        let mut g = Guest::new(&self.net, name, &self.ticket(role));
        self.pass(100, &mut [&mut g]);
        g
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

fn on_disk(board: &Path) -> Document {
    serial::load(board).unwrap()
}

#[test]
fn a_guest_gets_in_without_anybody_and_its_changes_are_saved_after_a_quiet_moment() {
    let dir = Folder::new("saved");
    let mut run = start(&dir.board(), &mut State::fresh().unwrap());
    let mut anna = run.join("Anna", Role::Edit);
    assert!(anna.client.has_snapshot(), "nobody had to accept");
    assert!(run.log.iter().any(|l| l == "guest \"Anna\" joined"), "{:?}", run.log);

    assert!(anna.put(boxed("drawn", 0.0), run.net.now()));
    run.pass(QUIET_MS / 2, &mut [&mut anna]);
    assert!(has(run.server.document(), "drawn"));
    assert!(!has(&on_disk(&dir.board()), "drawn"), "not written while changes may still come");
    run.pass(QUIET_MS, &mut [&mut anna]);
    assert!(has(&on_disk(&dir.board()), "drawn"));
}

#[test]
fn changes_that_never_stop_are_still_written() {
    let dir = Folder::new("busy");
    let mut run = start(&dir.board(), &mut State::fresh().unwrap());
    let mut anna = run.join("Anna", Role::Edit);
    for n in 0..(MAX_WAIT_MS / 1_000 + 2) {
        assert!(anna.put(boxed(&format!("n{n}"), 0.0), run.net.now()));
        run.pass(1_000, &mut [&mut anna]);
    }
    assert!(has(&on_disk(&dir.board()), "n0"), "never quiet, yet written");
}

#[test]
fn an_image_sent_by_a_guest_is_in_the_saved_file() {
    let dir = Folder::new("image");
    let mut run = start(&dir.board(), &mut State::fresh().unwrap());
    let mut anna = run.join("Anna", Role::Edit);
    let data: Vec<u8> = [&b"\x89PNG\r\n\x1a\n"[..], &[7; 3_000]].concat();
    let hash = hash_hex(&data);
    for c in chunks(&data, &hash, 1_024) {
        anna.client.send_ephemeral(Message::AssetChunk(c));
    }
    run.pass(100, &mut [&mut anna]);
    let image = ImageObj { frame: Frame::new(0.0, 0.0, 50.0, 50.0), asset: hash.as_str().into(), latex: None, mono: false, recolor: Vec::new() };
    let mut picture = Object::new(Kind::Image(image), Style::default());
    picture.id = "pic".into();
    assert!(anna.put(picture, run.net.now()));
    run.pass(QUIET_MS + 200, &mut [&mut anna]);
    let saved = on_disk(&dir.board());
    assert!(has(&saved, "pic"));
    assert_eq!(*saved.assets[&hash.as_str().into()].data, data);
}

#[test]
fn a_read_only_link_gives_read_only_access() {
    let dir = Folder::new("view");
    let mut run = start(&dir.board(), &mut State::fresh().unwrap());
    let mut viewer = run.join("Vera", Role::View);
    assert!(viewer.client.has_snapshot());
    assert!(!viewer.put(boxed("nope", 0.0), run.net.now()), "the guest knows it may not edit");
    run.pass(QUIET_MS + 200, &mut [&mut viewer]);
    assert!(!has(run.server.document(), "nope"));
}

#[test]
fn stopping_tells_the_guests_and_saves_the_last_change_at_once() {
    let dir = Folder::new("stop");
    let mut state = State::fresh().unwrap();
    let mut run = start(&dir.board(), &mut state);
    let mut anna = run.join("Anna", Role::Edit);
    assert!(anna.put(boxed("last", 0.0), run.net.now()));
    run.pass(50, &mut [&mut anna]);
    let Run { net, server, .. } = run;
    server.shutdown(net.now()).unwrap();
    assert!(has(&on_disk(&dir.board()), "last"), "written without waiting");
    for _ in 0..10 {
        net.advance(10);
        anna.pump(net.now());
    }
    assert!(anna.events.iter().any(|e| matches!(e, ClientEvent::Closed(ByeReason::HostLeft))), "{:?}", anna.events);
}

#[test]
fn after_a_restart_the_same_link_opens_the_same_board() {
    let dir = Folder::new("again");
    let mut state = State::fresh().unwrap();
    let mut run = start(&dir.board(), &mut state);
    let link = run.ticket(Role::Edit);
    let mut anna = run.join("Anna", Role::Edit);
    assert!(anna.put(boxed("kept", 0.0), run.net.now()));
    run.pass(50, &mut [&mut anna]);
    let Run { net, server, .. } = run;
    server.shutdown(net.now()).unwrap();

    state.save(&beside(&dir.board(), ".serve")).unwrap();
    let mut state = State::load_or_fresh(&beside(&dir.board(), ".serve")).unwrap();
    let mut run = start_on(net, &dir.board(), &mut state);
    assert_eq!(run.ticket(Role::Edit), link);
    let mut bob = Guest::new(&run.net, "Bob", &link);
    run.pass(100, &mut [&mut bob]);
    assert!(bob.has("kept"));
}

#[test]
fn a_guest_that_outlives_a_crash_follows_the_new_server_and_never_merges_blindly() {
    let dir = Folder::new("crash");
    let mut state = State::fresh().unwrap();
    let mut run = start(&dir.board(), &mut state);
    let mut anna = run.join("Anna", Role::Edit);
    assert!(anna.put(boxed("saved", 0.0), run.net.now()));
    run.pass(QUIET_MS + 200, &mut [&mut anna]);
    anna.lose_connection();
    assert!(anna.put(boxed("offline", 200.0), run.net.now()));
    let Run { net, server, .. } = run;
    drop(server);

    let mut run = start_on(net, &dir.board(), &mut state);
    anna.reconnect(&run.net, "Anna");
    run.pass(200, &mut [&mut anna]);
    assert!(anna.has("saved"));
    assert!(anna.events.iter().any(|e| matches!(e, ClientEvent::PendingDiscarded(1))), "the lost change is said: {:?}", anna.events);
    assert!(!anna.has("offline") && !has(run.server.document(), "offline"));
    let mut bob = run.join("Bob", Role::Edit);
    assert!(bob.put(boxed("later", 400.0), run.net.now()));
    run.pass(200, &mut [&mut anna, &mut bob]);
    assert!(anna.has("later"), "and Anna keeps following");
}

#[test]
fn new_links_end_the_old_ones() {
    let dir = Folder::new("links");
    let mut state = State::fresh().unwrap();
    let old = start(&dir.board(), &mut state).ticket(Role::Edit);
    state.new_links().unwrap();
    let mut run = start(&dir.board(), &mut state);
    assert_ne!(run.ticket(Role::Edit), old);
    let mut intruder = Guest::new(&run.net, "Old", &old);
    run.pass(500, &mut [&mut intruder]);
    assert!(!intruder.client.has_snapshot());
    assert!(run.server.host().members().is_empty() || run.server.host().members().iter().all(|m| m.name != "Old"));
}

#[test]
fn no_more_guests_than_allowed() {
    let dir = Folder::new("full");
    let mut run = start(&dir.board(), &mut State::fresh().unwrap());
    let link = run.ticket(Role::Edit);
    let mut guests: Vec<Guest> = ["a", "b", "c", "d"].iter().map(|n| Guest::new(&run.net, n, &link)).collect();
    let mut refs: Vec<&mut Guest> = guests.iter_mut().collect();
    run.pass(500, &mut refs);
    assert_eq!(guests.iter().filter(|g| g.client.has_snapshot()).count(), 3);
}

#[test]
fn a_board_changed_by_another_program_is_not_overwritten() {
    let dir = Folder::new("foreign");
    let mut run = start(&dir.board(), &mut State::fresh().unwrap());
    let mut anna = run.join("Anna", Role::Edit);
    let mut theirs = on_disk(&dir.board());
    theirs.pages[0].objects.push(boxed("theirs", 0.0));
    serial::save(&theirs, &dir.board()).unwrap();

    assert!(anna.put(boxed("ours", 200.0), run.net.now()));
    run.pass(QUIET_MS + 200, &mut [&mut anna]);
    let kept = on_disk(&dir.board());
    assert!(has(&kept, "theirs") && !has(&kept, "ours"), "their file was left alone");
    let aside = std::fs::read_dir(&dir.0)
        .unwrap()
        .filter_map(|e| Some(e.ok()?.path()))
        .find(|p| p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("plan.conflict-")))
        .expect("the board was written beside");
    assert!(has(&on_disk(&aside), "ours"));
    assert!(run.log.iter().any(|l| l.contains("changed by another program")), "{:?}", run.log);

    // the next changes go to the same other file
    assert!(anna.put(boxed("more", 400.0), run.net.now()));
    run.pass(QUIET_MS + 200, &mut [&mut anna]);
    assert!(has(&on_disk(&aside), "more"));
}

#[test]
fn a_failed_write_is_said_once_and_tried_again() {
    let dir = Folder::new("unwritable");
    let mut run = start(&dir.board(), &mut State::fresh().unwrap());
    let mut anna = run.join("Anna", Role::Edit);
    // a folder where the file should be: it can be neither read nor replaced
    std::fs::remove_file(dir.board()).unwrap();
    std::fs::create_dir(dir.board()).unwrap();
    assert!(anna.put(boxed("held", 0.0), run.net.now()));
    run.pass(4 * QUIET_MS, &mut [&mut anna]);
    assert_eq!(run.log.iter().filter(|l| l.starts_with("ERROR")).count(), 1, "{:?}", run.log);

    std::fs::remove_dir(dir.board()).unwrap();
    run.pass(2 * QUIET_MS, &mut [&mut anna]);
    assert!(has(&on_disk(&dir.board()), "held"), "{:?}", run.log);
}

#[test]
fn stopping_reports_a_board_that_cannot_be_written() {
    let dir = Folder::new("lost");
    let mut run = start(&dir.board(), &mut State::fresh().unwrap());
    let mut anna = run.join("Anna", Role::Edit);
    std::fs::remove_file(dir.board()).unwrap();
    std::fs::create_dir(dir.board()).unwrap();
    assert!(anna.put(boxed("lost", 0.0), run.net.now()));
    run.pass(50, &mut [&mut anna]);
    let now = run.net.now();
    assert!(run.server.shutdown(now).is_err());
}

#[test]
fn only_one_server_serves_a_board() {
    let dir = Folder::new("lock");
    let first = lock(&dir.board()).unwrap();
    let second = lock(&dir.board()).unwrap_err();
    assert!(second.to_string().contains("already serving"), "{second}");
    drop(first);
    lock(&dir.board()).unwrap();
}

#[test]
fn the_state_is_kept_never_shown_and_never_replaced_when_damaged() {
    let dir = Folder::new("state");
    let path = beside(&dir.board(), ".serve");
    let mut state = State::load_or_fresh(&path).unwrap();
    assert!(!path.exists(), "reading creates nothing");
    let first = state.next_start().unwrap();
    assert!(state.next_start().unwrap() > first);
    state.relay = Some("https://relay.example/".to_owned());
    state.save(&path).unwrap();
    assert_eq!(State::load_or_fresh(&path).unwrap(), state);
    let shown = format!("{state:?}");
    let stored = std::fs::read_to_string(&path).unwrap();
    let secret = stored.split('"').find(|part| part.len() == 64).unwrap();
    assert!(!shown.contains(secret) && !shown.contains("identity"), "{shown}");
    #[cfg(unix)]
    assert_eq!(std::os::unix::fs::PermissionsExt::mode(&std::fs::metadata(&path).unwrap().permissions()) & 0o777, 0o600);

    for damaged in ["", "{", "{\"version\": 1}", &stored.replace("\"version\": 1", "\"version\": 2"), &stored.replace(secret, "zz")] {
        std::fs::write(&path, damaged).unwrap();
        let error = format!("{:#}", State::load_or_fresh(&path).unwrap_err());
        assert!(!error.contains(secret), "{error}");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), damaged, "left as it was");
    }
}

#[test]
fn a_board_that_cannot_be_opened_is_left_alone() {
    let dir = Folder::new("open");
    assert!(open_board(&dir.board(), false).is_err());
    assert!(!dir.board().exists());
    let newer = r#"{"format":"inkboard","version":999,"document":{}}"#;
    for content in ["not a board", newer] {
        std::fs::write(dir.board(), content).unwrap();
        assert!(open_board(&dir.board(), true).is_err(), "{content}");
        assert_eq!(std::fs::read_to_string(dir.board()).unwrap(), content);
    }
}

/// Notes what the board file held when the network was released.
struct Watching {
    inner: inkboard_session::sim::SimTransport,
    board: PathBuf,
    held_at_release: Arc<Mutex<Option<Document>>>,
}

impl HostTransport for Watching {
    fn accept(&mut self) -> Option<Box<dyn Connection>> {
        Transport::accept(&mut self.inner).map(|c| Box::new(c) as Box<dyn Connection>)
    }
    fn release(self: Box<Self>) {
        *self.held_at_release.lock().unwrap() = serial::load(&self.board).ok();
    }
}

fn options() -> Options {
    let state = State::fresh().unwrap();
    Options { name: "Server".to_owned(), max_guests: 3, keys: state.keys, first_participant: 1, entropy_seed: Some(11) }
}

#[test]
fn the_board_is_written_before_the_network_is_released() {
    let dir = Folder::new("order");
    let net = SimNet::new(3, NetConfig::ideal());
    let held = Arc::new(Mutex::new(None));
    let listener = Watching { inner: net.transport(HOST_ID), board: dir.board(), held_at_release: held.clone() };
    let server = Server::start(dir.board(), open_board(&dir.board(), true).unwrap(), options(), Box::new(listener)).unwrap();
    let mut run = Run { net, server, log: Vec::new() };
    let mut anna = run.join("Anna", Role::Edit);
    assert!(anna.put(boxed("last", 0.0), run.net.now()));
    run.pass(50, &mut [&mut anna]);
    let now = run.net.now();
    run.server.shutdown(now).unwrap();
    // releasing can be slow, and whoever asked us to stop may kill us meanwhile
    let held = held.lock().unwrap().clone().expect("the network was released");
    assert!(has(&held, "last"));
}

#[test]
fn a_change_made_while_the_server_was_starting_is_not_overwritten() {
    let dir = Folder::new("early");
    let opened = open_board(&dir.board(), true).unwrap();
    // another program writes between the read and the start (the network can take twenty seconds)
    let mut theirs = on_disk(&dir.board());
    theirs.pages[0].objects.push(boxed("theirs", 0.0));
    serial::save(&theirs, &dir.board()).unwrap();

    let net = SimNet::new(3, NetConfig::ideal());
    let server = Server::start(dir.board(), opened, options(), Box::new(net.transport(HOST_ID))).unwrap();
    let mut run = Run { net, server, log: Vec::new() };
    let mut anna = run.join("Anna", Role::Edit);
    assert!(anna.put(boxed("ours", 200.0), run.net.now()));
    run.pass(QUIET_MS + 200, &mut [&mut anna]);
    let kept = on_disk(&dir.board());
    assert!(has(&kept, "theirs") && !has(&kept, "ours"), "their file was left alone: {:?}", run.log);
}

#[test]
fn an_image_nothing_shows_any_more_leaves_the_file_but_can_still_come_back() {
    let dir = Folder::new("prune");
    let mut run = start(&dir.board(), &mut State::fresh().unwrap());
    let mut anna = run.join("Anna", Role::Edit);
    let data: Vec<u8> = [&b"\x89PNG\r\n\x1a\n"[..], &[9; 2_000]].concat();
    let hash = hash_hex(&data);
    for c in chunks(&data, &hash, 1_024) {
        anna.client.send_ephemeral(Message::AssetChunk(c));
    }
    run.pass(100, &mut [&mut anna]);
    let image = ImageObj { frame: Frame::new(0.0, 0.0, 50.0, 50.0), asset: hash.as_str().into(), latex: None, mono: false, recolor: Vec::new() };
    let mut picture = Object::new(Kind::Image(image), Style::default());
    picture.id = "pic".into();
    assert!(anna.put(picture, run.net.now()));
    run.pass(QUIET_MS + 200, &mut [&mut anna]);
    assert_eq!(on_disk(&dir.board()).assets.len(), 1);

    let page = anna.client.doc().pages[0].id.clone();
    assert!(anna.client.edit(vec![WireOp::Delete { page, ids: vec!["pic".into()] }], run.net.now()).is_some());
    run.pass(QUIET_MS + 200, &mut [&mut anna]);
    assert!(on_disk(&dir.board()).assets.is_empty(), "the file does not keep it");
    assert_eq!(run.server.document().assets.len(), 1, "memory does, for an undo");
}

#[test]
fn saving_never_writes_through_a_file_that_is_already_there() {
    let dir = Folder::new("tmp");
    // the name the application uses for its own temporary file
    let theirs = dir.board().with_extension("tmp-save");
    std::fs::write(&theirs, "somebody else's").unwrap();
    let mut run = start(&dir.board(), &mut State::fresh().unwrap());
    let mut anna = run.join("Anna", Role::Edit);
    assert!(anna.put(boxed("drawn", 0.0), run.net.now()));
    run.pass(QUIET_MS + 200, &mut [&mut anna]);
    assert!(has(&on_disk(&dir.board()), "drawn"));
    assert_eq!(std::fs::read_to_string(&theirs).unwrap(), "somebody else's");
    let leftovers = std::fs::read_dir(&dir.0).unwrap().filter(|e| e.as_ref().is_ok_and(|e| e.file_name().to_string_lossy().ends_with(".tmp"))).count();
    assert_eq!(leftovers, 0);
}

#[test]
fn a_name_cannot_pass_for_a_line_of_the_server() {
    let dir = Folder::new("name");
    let mut run = start(&dir.board(), &mut State::fresh().unwrap());
    let _liar = run.join("ERROR: disk full", Role::Edit);
    assert!(run.log.iter().all(|l| !l.starts_with("ERROR")), "{:?}", run.log);
    assert!(run.log.iter().any(|l| l.starts_with("guest \"ERROR")), "{:?}", run.log);
}

#[test]
fn hidden_addresses_leave_only_the_relay_in_the_links() {
    let relay = "https://relay.example/".to_owned();
    let addr = HostAddress { host: HOST_ID.to_owned(), relays: vec![relay.clone(), "203.0.113.7:4000".to_owned(), "[2001:db8::1]:4000".to_owned()] };
    assert_eq!(without_direct_addresses(&addr), HostAddress { host: HOST_ID.to_owned(), relays: vec![relay] });
}
