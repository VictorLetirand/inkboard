//! A served board: the host of a shared session driven by a plain loop, with nobody in front of it. Whoever holds a link is let in with
//! the rights of that link. The transport and the clock are given by the caller, so that everything here runs on a simulated network.

pub mod agent;
pub mod auth;
pub mod folder;
pub mod http;
pub mod points;
pub mod router;
pub mod save;
pub mod state;
pub mod web;

use anyhow::{Context, Result};
use inkboard_core::editor::Editor;
use inkboard_core::model::Document;
use inkboard_core::serial;
use inkboard_host::{HostAddress, HostConfig, HostEvent, HostKeys, HostTransport, SessionHost, web_link_on};
use inkboard_session::crypto::Link;
use inkboard_session::proto::Role;
use save::{Saved, Saver};
use state::NUMBERS_PER_START;
use std::fmt::Write as _;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug)]
pub struct Options {
    /// Name of the server in the list of participants.
    pub name: String,
    /// Guests present at once, at most.
    pub max_guests: usize,
    pub keys: HostKeys,
    pub first_participant: u32,
    /// Tests only: reproducible randomness.
    pub entropy_seed: Option<u64>,
}

/// A board as it was read: the document and what its file held then, so that a later change by another program is noticed.
#[derive(Debug)]
pub struct Board {
    pub doc: Document,
    pub on_disk: u64,
}

/// The address with the direct (IP) addresses of this machine left out: guests then reach it through the relay named in the links.
#[must_use]
pub fn without_direct_addresses(addr: &HostAddress) -> HostAddress {
    let relays = addr.relays.iter().filter(|h| h.parse::<SocketAddr>().is_err()).cloned().collect();
    HostAddress { host: addr.host.clone(), relays }
}

/// The links of one kind of access. **Secret**: anyone who reads them gets in.
#[derive(Clone, PartialEq, Eq)]
pub struct BoardLink {
    /// `Edit` or `Read-only`.
    pub title: &'static str,
    /// The link the application opens.
    pub native: String,
    /// The link a browser opens, on the web page given.
    pub web: Option<String>,
}

/// Never shows a link.
impl std::fmt::Debug for BoardLink {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BoardLink").field("title", &self.title).finish_non_exhaustive()
    }
}

/// The edit and read-only links of `keys`.
///
/// # Errors
/// When the address does not fit in a link.
pub fn board_links(keys: &HostKeys, addr: &HostAddress, web_page: &str) -> Result<Vec<BoardLink>> {
    let base = HostConfig::default().link_base;
    [("Edit", Role::Edit), ("Read-only", Role::View)]
        .into_iter()
        .map(|(title, role)| {
            let native = Link { base: base.clone(), ticket: keys.ticket(role, &addr.host, &addr.relays)? }.to_url();
            let web = web_link_on(web_page, &native);
            Ok(BoardLink { title, native, web })
        })
        .collect()
}

/// What a `.links` file holds: the edit and read-only links of `keys`, for the application and for a browser. `ending` says how to
/// end them: people paste what they read into a shell, so it must hold nothing that comes from a file or folder name. **Secret**:
/// anyone who reads the result gets in.
///
/// # Errors
/// When the address does not fit in a link.
pub fn links_text(keys: &HostKeys, addr: &HostAddress, web_page: &str, ending: &str) -> Result<String> {
    let mut out = format!("Anyone who holds a link gets in with its rights. {ending}\n");
    for BoardLink { title, native, web } in board_links(keys, addr, web_page)? {
        write!(out, "\n{title}\n  application: {native}\n")?;
        if let Some(web) = web {
            writeln!(out, "  browser:     {web}")?;
        }
    }
    Ok(out)
}

/// Loads the board of `path`, or makes an empty one when `create` is set and the file does not exist.
///
/// # Errors
/// When the file is missing without `create`, damaged, from a newer version, or cannot be written when created. The file is
/// never touched when it exists.
pub fn open_board(path: &Path, create: bool) -> Result<Board> {
    if !path.exists() && create {
        let name = path.file_stem().and_then(|s| s.to_str()).unwrap_or("Untitled");
        let doc = Document::new(name);
        let on_disk = save::write_board(&doc, path).with_context(|| format!("cannot create {}", path.display()))?;
        return Ok(Board { doc, on_disk });
    }
    // read once: the document and the reference for later changes come from the same bytes
    let text = std::fs::read_to_string(path).with_context(|| format!("cannot open {}", path.display()))?;
    let doc = serial::from_json(&text).with_context(|| format!("cannot open {}", path.display()))?;
    Ok(Board { doc, on_disk: save::hash(text.as_bytes()) })
}

pub struct Server {
    host: SessionHost,
    ed: Editor,
    saver: Saver,
    /// The board file as it was given: where the agent finds it.
    home: PathBuf,
    agent: agent::BoardAgent,
    /// The time of day, for the names of restore points.
    wall: folder::WallClock,
    /// Where the calls of an agent come from, for a board served alone.
    link: Option<agent::AgentLink>,
}

/// Counts only: the session holds secrets and the board's content.
impl std::fmt::Debug for Server {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Server").field("host", &self.host).finish_non_exhaustive()
    }
}

impl Server {
    /// Serves `board`, read from `path`.
    ///
    /// # Errors
    /// When the session cannot start.
    pub fn start(path: PathBuf, board: Board, options: Options, transport: Box<dyn HostTransport>) -> Result<Self> {
        let ed = Editor::new(board.doc);
        let saver = Saver::new(path.clone(), board.on_disk, &ed);
        let defaults = HostConfig::default();
        let cfg = HostConfig {
            host_name: inkboard_host::sanitize_name(&options.name, &defaults.host_name),
            // the host counts as a participant
            max_participants: options.max_guests.saturating_add(1),
            auto_accept_view: true,
            keys: Some(options.keys),
            first_participant: options.first_participant,
            max_admissions: NUMBERS_PER_START,
            entropy_seed: options.entropy_seed,
            ..defaults
        };
        let host = SessionHost::start(cfg, &ed, transport)?;
        Ok(Self { host, ed, saver, home: path, agent: agent::BoardAgent::default(), wall: folder::WallClock::system(), link: None })
    }

    #[must_use]
    pub fn host(&self) -> &SessionHost {
        &self.host
    }

    #[must_use]
    pub fn document(&self) -> &Document {
        &self.ed.doc
    }

    /// One turn of the loop: receive, let newcomers in, send, save when it is time. Returns what is worth a line in the log, which
    /// never holds a key, a link or anything of the board's content.
    pub fn step(&mut self, now: u64) -> Vec<String> {
        let mut log = self.pump_agent(now);
        log.extend(self.turn(now).0);
        log
    }

    /// [`Server::step`], and whether the saver found that the board file is gone.
    fn turn(&mut self, now: u64) -> (Vec<String>, bool) {
        let mut log = self.receive(now);
        let saved = self.saver.tick(&self.ed, now);
        let gone = saved == Saved::Gone;
        log.extend(report(saved));
        (log, gone)
    }

    /// The part of a turn that does not write: receive, let newcomers in, send.
    fn receive(&mut self, now: u64) -> Vec<String> {
        self.host.poll(&mut self.ed, now);
        agent::show(&mut self.host, &mut self.agent);
        for request in self.host.pending() {
            self.host.accept(request.request, request.key_role);
        }
        self.host.take_events().into_iter().filter_map(describe).collect()
    }

    /// Takes what already arrived, saves, then tells the guests the session is over and releases the network. Saving comes first:
    /// releasing waits for slow guests, and whoever asked us to stop may not wait that long.
    ///
    /// # Errors
    /// The reason the board could not be written; the session is closed all the same.
    pub fn shutdown(mut self, now: u64) -> Result<Vec<String>, String> {
        // no more calls of the agent: who waits is told the server is stopping
        self.link = None;
        let mut log = self.step(now);
        let saved = self.saver.flush(&self.ed);
        self.host.stop();
        log.extend(report(saved?));
        Ok(log)
    }
}

fn describe(event: HostEvent) -> Option<String> {
    match event {
        HostEvent::Joined { name, .. } => Some(format!("guest {name:?} joined")),
        HostEvent::Left { name, .. } => Some(format!("guest {name:?} left")),
        HostEvent::Excluded { name, reason, .. } => Some(format!("guest {name:?} was removed: {reason}")),
        HostEvent::Warned { name, reason, .. } => Some(format!("guest {name:?} was warned: {reason}")),
        // requests are answered at once; the rest is what participants show each other
        _ => None,
    }
}

fn report(saved: Saved) -> Option<String> {
    match saved {
        // a served folder says it itself
        Saved::Nothing | Saved::Gone => None,
        Saved::Written(path) => Some(format!("saved {}", path.display())),
        Saved::Aside(path) => Some(format!("the board file was changed by another program: it was left alone, saving to {} from now on", path.display())),
        Saved::Failed(why) => Some(format!("ERROR: {why} (will try again)")),
    }
}
