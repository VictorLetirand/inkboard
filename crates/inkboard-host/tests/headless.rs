//! The host without any interface: a plain loop, an `Editor`, a transport and a clock are all it needs.

use inkboard_core::geom::Frame;
use inkboard_core::model::{Document, Object};
use inkboard_core::style::Style;
use inkboard_core::{BoxGeom, Editor, Label};
use inkboard_host::{HostAddress, HostConfig, HostText, HostTransport, SessionHost};
use inkboard_session::crypto::{FrameCipher, Link, SecureChannel, SeededEntropy, Side, join_proof};
use inkboard_session::proto::Role;
use inkboard_session::sim::{NetConfig, SimConn, SimNet, SimTransport};
use inkboard_session::transport::{Connection, Transport};
use inkboard_session::{Client, ClientConfig, ClientEvent, JsonCodec, WireOp};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

const HOST_ID: &str = "host";

/// The simulated listener, noting when the host releases it.
struct Listener {
    inner: SimTransport,
    released: Arc<AtomicBool>,
}

impl HostTransport for Listener {
    fn accept(&mut self) -> Option<Box<dyn Connection>> {
        Transport::accept(&mut self.inner).map(|c| Box::new(c) as Box<dyn Connection>)
    }
    fn release(self: Box<Self>) {
        self.released.store(true, Ordering::SeqCst);
    }
}

struct Guest {
    client: Client,
    conn: SimConn,
    chan: SecureChannel,
}

impl Guest {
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
    }
}

struct Session {
    net: SimNet,
    ed: Editor,
    host: SessionHost,
    released: Arc<AtomicBool>,
}

impl Session {
    fn start(cfg: HostConfig) -> Self {
        let net = SimNet::new(1, NetConfig::ideal());
        let mut ed = Editor::new(Document::new("board"));
        ed.insert(boxed("from-host", 0.0));
        let released = Arc::new(AtomicBool::new(false));
        let listener = Listener { inner: net.transport(HOST_ID), released: released.clone() };
        let host = SessionHost::start(HostConfig { entropy_seed: Some(7), ..cfg }, &ed, Box::new(listener)).unwrap();
        Self { net, ed, host, released }
    }

    fn connect(&self, name: &str) -> Guest {
        let addr = HostAddress { host: HOST_ID.to_owned(), relays: Vec::new() };
        let ticket = Link::parse(&self.host.link(Role::Edit, &addr).unwrap()).unwrap().ticket;
        let cfg = ClientConfig::new(name, ticket.role, join_proof(&ticket.key, name, ticket.role));
        let chan = SecureChannel::new(FrameCipher::new(&ticket.key, Side::Guest), Box::new(JsonCodec), Box::new(SeededEntropy::new(2)), 1 << 22);
        let conn = self.net.transport("guest").connect(HOST_ID).unwrap();
        let mut client = Client::new(cfg);
        client.connect(self.net.now());
        Guest { client, conn, chan }
    }

    /// A few turns of the loop a program without an interface would run; every newcomer is accepted.
    fn run(&mut self, guest: &mut Guest) {
        for _ in 0..10 {
            self.net.advance(10);
            let now = self.net.now();
            self.host.poll(&mut self.ed, now);
            for p in self.host.pending() {
                self.host.accept(p.request, Role::Edit);
            }
            guest.pump(now);
        }
    }
}

fn boxed(id: &str, x: f64) -> Object {
    let mut o = Object::new_box(BoxGeom::Rect, Frame::new(x, 0.0, 100.0, 60.0), Style::default(), Label::default());
    o.id = id.into();
    o
}

#[test]
fn a_guest_joins_edits_and_the_host_releases_the_transport() {
    let mut s = Session::start(HostConfig::default());
    let mut g = s.connect("Anna");
    s.run(&mut g);
    let page = s.ed.doc.pages[0].id.clone();
    assert!(g.client.doc().pages[0].get(&"from-host".into()).is_some(), "the guest got the board");

    let put = WireOp::Put { page, object: Box::new(boxed("from-guest", 200.0)) };
    assert!(g.client.edit(vec![put], s.net.now()).is_some());
    s.run(&mut g);
    assert!(s.ed.doc.pages[0].get(&"from-guest".into()).is_some(), "the guest's change reached the host's board");

    s.ed.insert(boxed("later", 400.0));
    s.run(&mut g);
    assert!(g.client.doc().pages[0].get(&"later".into()).is_some(), "the host's change reached the guest");

    assert!(!s.released.load(Ordering::SeqCst));
    s.host.stop();
    assert!(!s.host.is_running());
    assert!(s.released.load(Ordering::SeqCst), "stopping frees the transport");
}

fn nameless_guest(cfg: HostConfig) -> Vec<String> {
    let mut s = Session::start(cfg);
    let mut g = s.connect("\u{3164}");
    s.run(&mut g);
    s.host.members().into_iter().map(|m| m.name).collect()
}

fn shout(text: HostText) -> String {
    format!("{text:?}!").to_uppercase()
}

#[test]
fn texts_are_english_unless_the_caller_translates_them() {
    assert_eq!(nameless_guest(HostConfig::default()), ["Guest"]);
    assert_eq!(nameless_guest(HostConfig { text: shout, ..HostConfig::default() }), ["GUEST!"]);
}

#[test]
fn the_same_keys_give_the_same_links() {
    let first = Session::start(HostConfig::default());
    let kept = first.host.keys().clone();
    let again = Session::start(HostConfig { keys: Some(kept.clone()), ..HostConfig::default() });
    assert_eq!(again.host.keys(), &kept);
    let addr = HostAddress { host: HOST_ID.to_owned(), relays: Vec::new() };
    for role in [Role::Edit, Role::View] {
        assert_eq!(first.host.link(role, &addr).unwrap(), again.host.link(role, &addr).unwrap());
    }
}

/// A host that dies without a word and comes back with the same links and an older copy of the board, while a guest keeps trying.
fn restart_under_a_guest(first_participant_after: u32) -> (Session, Guest) {
    let mut before = Session::start(HostConfig::default());
    let mut guest = before.connect("Anna");
    before.run(&mut guest);
    for n in 0..5 {
        before.ed.insert(boxed(&format!("before-{n}"), f64::from(n) * 120.0));
        before.run(&mut guest);
    }
    let (net, keys, saved) = (before.net.clone(), before.host.keys().clone(), before.ed.doc.clone());
    // a change the first host never hears of
    let page = saved.pages[0].id.clone();
    guest.conn.close();
    guest.client.connection_lost();
    assert!(guest.client.edit(vec![WireOp::Put { page, object: Box::new(boxed("offline", 900.0)) }], net.now()).is_some());
    drop(before);

    let mut ed = Editor::new(saved);
    ed.insert(boxed("after-restart", 1200.0));
    let released = Arc::new(AtomicBool::new(false));
    let listener = Listener { inner: net.transport(HOST_ID), released: released.clone() };
    let cfg = HostConfig { entropy_seed: Some(8), keys: Some(keys), first_participant: first_participant_after, ..HostConfig::default() };
    let host = SessionHost::start(cfg, &ed, Box::new(listener)).unwrap();
    let mut after = Session { net, ed, host, released };

    guest.conn = after.net.transport("guest").connect(HOST_ID).unwrap();
    guest.client.connect(after.net.now());
    after.run(&mut guest);
    (after, guest)
}

fn has(doc: &Document, id: &str) -> bool {
    doc.pages[0].get(&id.into()).is_some()
}

#[test]
fn a_guest_follows_a_restarted_host_whose_participant_numbers_are_new() {
    let (mut after, mut guest) = restart_under_a_guest(1_000);
    assert!(has(guest.client.doc(), "after-restart"), "the guest holds the board of the restarted host");
    // what had not reached the first host is given up, and said, rather than applied on top of another board
    assert!(guest.client.take_events().iter().any(|e| matches!(e, ClientEvent::PendingDiscarded(1))));
    assert!(!has(&after.ed.doc, "offline"));
    assert!(!has(guest.client.doc(), "offline"));
    after.ed.insert(boxed("later", 1500.0));
    after.run(&mut guest);
    assert!(has(guest.client.doc(), "later"), "and it keeps following");
}

#[test]
fn a_session_never_gives_more_numbers_than_it_was_allowed() {
    let mut s = Session::start(HostConfig { first_participant: 100, max_admissions: 1, ..HostConfig::default() });
    let mut first = s.connect("Anna");
    s.run(&mut first);
    assert!(first.client.has_snapshot());
    first.conn.close();
    first.client.connection_lost();
    // even once the first one is gone, its number is spent: there is no next one
    for _ in 0..3 {
        s.net.advance(100_000);
        s.host.poll(&mut s.ed, s.net.now());
    }
    let mut second = s.connect("Bob");
    s.run(&mut second);
    assert!(!second.client.has_snapshot());
}
