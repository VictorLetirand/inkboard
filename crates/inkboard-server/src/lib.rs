//! A served board: the host of a shared session driven by a plain loop, with nobody in front of it. Whoever holds a link is let in with
//! the rights of that link. The transport and the clock are given by the caller, so that everything here runs on a simulated network.

pub mod save;
pub mod state;

use anyhow::{Context, Result};
use inkboard_core::editor::Editor;
use inkboard_core::model::Document;
use inkboard_core::serial;
use inkboard_host::{HostConfig, HostEvent, HostKeys, HostTransport, SessionHost};
use save::{Saved, Saver};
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

/// Loads the board of `path`, or makes an empty one when `create` is set and the file does not exist.
///
/// # Errors
/// When the file is missing without `create`, damaged, from a newer version, or cannot be written when created. The file is
/// never touched when it exists.
pub fn open_board(path: &Path, create: bool) -> Result<Document> {
    if !path.exists() && create {
        let name = path.file_stem().and_then(|s| s.to_str()).unwrap_or("Untitled");
        let doc = Document::new(name);
        serial::save(&doc, path).with_context(|| format!("cannot create {}", path.display()))?;
        return Ok(doc);
    }
    serial::load(path).with_context(|| format!("cannot open {}", path.display()))
}

pub struct Server {
    host: SessionHost,
    ed: Editor,
    saver: Saver,
}

/// Counts only: the session holds secrets and the board's content.
impl std::fmt::Debug for Server {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Server").field("host", &self.host).finish_non_exhaustive()
    }
}

impl Server {
    /// Serves the document `doc`, kept in `path`.
    ///
    /// # Errors
    /// When the file cannot be read or the session cannot start.
    pub fn start(path: PathBuf, doc: Document, options: Options, transport: Box<dyn HostTransport>) -> Result<Self> {
        let ed = Editor::new(doc);
        let saver = Saver::new(path, &ed)?;
        let defaults = HostConfig::default();
        let cfg = HostConfig {
            host_name: inkboard_host::sanitize_name(&options.name, &defaults.host_name),
            // the host counts as a participant
            max_participants: options.max_guests.saturating_add(1),
            auto_accept_view: true,
            keys: Some(options.keys),
            first_participant: options.first_participant,
            entropy_seed: options.entropy_seed,
            ..defaults
        };
        let host = SessionHost::start(cfg, &ed, transport)?;
        Ok(Self { host, ed, saver })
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
        self.host.poll(&mut self.ed, now);
        for request in self.host.pending() {
            self.host.accept(request.request, request.key_role);
        }
        let mut log: Vec<String> = self.host.take_events().into_iter().filter_map(describe).collect();
        log.extend(report(self.saver.tick(&self.ed, now)));
        log
    }

    /// Takes what already arrived, tells the guests the session is over, saves and releases the network.
    ///
    /// # Errors
    /// The reason the board could not be written; the session is closed all the same.
    pub fn shutdown(mut self, now: u64) -> Result<Vec<String>, String> {
        let mut log = self.step(now);
        self.host.stop();
        log.extend(report(self.saver.flush(&self.ed)?));
        Ok(log)
    }
}

fn describe(event: HostEvent) -> Option<String> {
    match event {
        HostEvent::Joined { name, .. } => Some(format!("{name} joined")),
        HostEvent::Left { name, .. } => Some(format!("{name} left")),
        HostEvent::Excluded { name, reason, .. } => Some(format!("{name} was removed: {reason}")),
        HostEvent::Warned { name, reason, .. } => Some(format!("{name} was warned: {reason}")),
        // requests are answered at once; the rest is what participants show each other
        _ => None,
    }
}

fn report(saved: Saved) -> Option<String> {
    match saved {
        Saved::Nothing => None,
        Saved::Written(path) => Some(format!("saved {}", path.display())),
        Saved::Aside(path) => Some(format!("the board file was changed by another program: it was left alone, saving to {} from now on", path.display())),
        Saved::Failed(why) => Some(format!("ERROR: {why} (will try again)")),
    }
}
