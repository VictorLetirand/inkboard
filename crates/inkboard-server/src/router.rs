//! One listener for several sessions. A new connection says whose it is with its first frame, which only the keys of one board open.
//! Until then it belongs to nobody: little is kept for it, not for long, and nothing is ever said to it.

use inkboard_host::HostTransport;
use inkboard_session::crypto::{Entropy, OsEntropy};
use inkboard_session::error::Result;
use inkboard_session::transport::Connection;
use std::cell::RefCell;
use std::collections::VecDeque;
use std::fmt;
use std::rc::Rc;

/// A connection that has sent nothing after this long is closed.
pub const FIRST_FRAME_MS: u64 = 5_000;
/// Largest first frame looked at. The largest `Hello` of this version (the longest name allowed, asking for a place back) makes a
/// frame under 400 bytes, which a test measures; the rest is room for what a later version may add.
pub const MAX_FIRST_FRAME: usize = 2 << 10;
/// Connections waiting for their first frame, all boards together.
pub const MAX_WAITING: usize = 64;
/// Of those, how many one transport identity may hold.
pub const MAX_WAITING_PER_PEER: usize = 6;
/// First frames looked at per `poll`, at most: each is tried against the keys of every board.
pub const MAX_TRIES_PER_POLL: usize = 32;
/// New connections taken per `poll`, so that a flood of them cannot hold the loop.
const MAX_ACCEPTS_PER_POLL: usize = MAX_WAITING;

/// A connection handed over to its session: the frame the router read comes first again.
struct Replayed {
    first: Option<Vec<u8>>,
    inner: Box<dyn Connection>,
}

impl Connection for Replayed {
    fn peer(&self) -> &str {
        self.inner.peer()
    }
    fn send(&mut self, frame: &[u8]) -> Result<()> {
        self.inner.send(frame)
    }
    fn recv(&mut self) -> Option<Vec<u8>> {
        self.first.take().or_else(|| self.inner.recv())
    }
    fn is_open(&self) -> bool {
        self.inner.is_open()
    }
    fn close(&mut self) {
        self.inner.close();
    }
    fn queued_bytes(&self) -> usize {
        self.inner.queued_bytes()
    }
}

/// The connections of one session: its caller puts them in, the session takes them as from a listener of its own.
#[derive(Clone, Default)]
pub struct Inbox(Rc<RefCell<VecDeque<Box<dyn Connection>>>>);

impl Inbox {
    pub fn push(&self, connection: Box<dyn Connection>) {
        self.0.borrow_mut().push_back(connection);
    }
}

impl fmt::Debug for Inbox {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Inbox").field("waiting", &self.0.borrow().len()).finish()
    }
}

impl HostTransport for Inbox {
    fn accept(&mut self) -> Option<Box<dyn Connection>> {
        self.0.borrow_mut().pop_front()
    }
}

struct Waiting {
    since: u64,
    connection: Box<dyn Connection>,
}

enum Look<T> {
    Silent(Box<dyn Connection>),
    Owned(T, Box<dyn Connection>),
    Refused,
}

fn look<T>(mut connection: Box<dyn Connection>, owner: &mut impl FnMut(&[u8]) -> Option<T>) -> Look<T> {
    let Some(frame) = connection.recv() else { return Look::Silent(connection) };
    // the size is checked before any key is tried
    let found = if frame.len() <= MAX_FIRST_FRAME { owner(&frame) } else { None };
    let Some(found) = found else {
        connection.close();
        return Look::Refused;
    };
    Look::Owned(found, Box::new(Replayed { first: Some(frame), inner: connection }))
}

/// Which of `count` connections gives its place: at random, so that a flood cannot tell how long to go on for one in particular to
/// be gone. The oldest should the system give no randomness.
fn any_of(count: usize) -> usize {
    let mut bytes = [0u8; 8];
    if count == 0 || OsEntropy.fill(&mut bytes).is_err() {
        return 0;
    }
    usize::try_from(u64::from_le_bytes(bytes) % count as u64).unwrap_or(0)
}

pub struct Router {
    listener: Box<dyn HostTransport>,
    /// Oldest first.
    waiting: Vec<Waiting>,
}

impl fmt::Debug for Router {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Router").field("waiting", &self.waiting.len()).finish_non_exhaustive()
    }
}

impl Router {
    #[must_use]
    pub fn new(listener: Box<dyn HostTransport>) -> Self {
        Self { listener, waiting: Vec::new() }
    }

    /// Connections that have not sent anything yet.
    #[must_use]
    pub fn waiting(&self) -> usize {
        self.waiting.len()
    }

    /// Takes the new connections and returns those whose first frame `owner` recognized, each with what it recognized. `owner` is
    /// asked about [`MAX_TRIES_PER_POLL`] frames at most: the rest have their turn at the next calls, oldest first.
    pub fn poll<T>(&mut self, now: u64, mut owner: impl FnMut(&[u8]) -> Option<T>) -> Vec<(T, Box<dyn Connection>)> {
        let mut routed = Vec::new();
        let mut tries = MAX_TRIES_PER_POLL;
        // those already waiting first: they make room for the newcomers
        for mut w in std::mem::take(&mut self.waiting) {
            // not looked at, so not known to be silent
            if tries == 0 {
                self.waiting.push(w);
                continue;
            }
            match look(w.connection, &mut owner) {
                Look::Owned(found, connection) => {
                    tries -= 1;
                    routed.push((found, connection));
                }
                Look::Silent(connection) => {
                    w.connection = connection;
                    if w.connection.is_open() && now.saturating_sub(w.since) < FIRST_FRAME_MS {
                        self.waiting.push(w);
                    } else {
                        w.connection.close();
                    }
                }
                Look::Refused => tries -= 1,
            }
        }
        for _ in 0..MAX_ACCEPTS_PER_POLL {
            let Some(connection) = self.listener.accept() else { break };
            if tries == 0 {
                self.hold(now, connection);
                continue;
            }
            // a frame that is already there takes no place among those waiting
            match look(connection, &mut owner) {
                Look::Owned(found, connection) => {
                    tries -= 1;
                    routed.push((found, connection));
                }
                Look::Silent(connection) => self.hold(now, connection),
                Look::Refused => tries -= 1,
            }
        }
        routed
    }

    fn hold(&mut self, now: u64, mut connection: Box<dyn Connection>) {
        let from_peer = self.waiting.iter().filter(|w| w.connection.peer() == connection.peer()).count();
        if !connection.is_open() || from_peer >= MAX_WAITING_PER_PEER {
            return connection.close();
        }
        if self.waiting.len() >= MAX_WAITING {
            // silent strangers must not keep the others out: the newcomer is never turned away
            self.waiting.remove(any_of(self.waiting.len())).connection.close();
        }
        self.waiting.push(Waiting { since: now, connection });
    }

    /// Closes what is waiting and releases the network.
    pub fn release(mut self) {
        for w in &mut self.waiting {
            w.connection.close();
        }
        self.listener.release();
    }
}
