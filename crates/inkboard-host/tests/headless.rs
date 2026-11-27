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
use inkboard_session::{Client, ClientConfig, JsonCodec, WireOp};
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
