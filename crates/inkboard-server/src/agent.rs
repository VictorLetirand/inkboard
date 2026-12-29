//! An agent on the server's machine (`serve --agent`): `inkboard-mcp` reaches the served boards over 127.0.0.1 with the protocol it
//! uses with the application. Network threads only read requests and check the token; the server's loop runs them, one per turn, on
//! the board's editor, and the session then relays the change like any other of the host's.
//!
//! Anyone who holds a link writes on a served board, so everything the agent reads from one is marked untrusted, and it never puts a
//! file of the machine on a board nor writes one.

use crate::folder::plain_or_absent;
use crate::points;
use crate::save::Saved;
use crate::state::beside;
use crate::{Server, report};
use anyhow::{Context, Result};
use inkboard_core::geom::Pt;
use inkboard_core::restore::Point;
use inkboard_core::{Editor, Id};
use inkboard_host::agent::{is_look_tool, relayed, steps};
pub use inkboard_mcp::live::Reply;
use inkboard_mcp::live::{Guard, Listener, Settings, UNTRUSTED_TEXT, apply, mark_authors, status, touches_local_files};
use inkboard_mcp::tools::Snapshot;
use inkboard_session::crypto::{OsEntropy, random_token};
use serde_json::{Value, json};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;

/// Discovery file of a served folder.
pub const FOLDER_DISCOVERY: &str = ".inkboard-server.live.json";
/// The agent in the list of what the guests see act.
const NAME: &str = "Agent";
/// Changes of the agent further apart than this are two sessions, each with a restore point before it.
const SESSION_MS: u64 = 10 * 60 * 1_000;
/// Refused tokens are said at most this often.
const SAY_REFUSED_MS: u64 = 60_000;
/// A second less than `inkboard-mcp` waits, so that it gets the answer rather than giving up and turning to the file.
const SETTINGS: Settings = Settings {
    answer_within: Duration::from_secs(29),
    not_run: "the server is busy: the call was not run, try again later",
    still_running: "the server is busy: the call is still running and may yet be applied; look at the board before trying again",
    closing: "the server is stopping",
    guard: Some(Guard {
        max_waiting: 8,
        request_within: Duration::from_secs(10),
        free_wrong_tokens: 3,
        penalty: Duration::from_secs(1),
        max_penalized: 8,
        pause: std::thread::sleep,
    }),
};
const REFUSED: &str = "Refused: on a server, anyone who holds a link can write on the board, and what they write is untrusted. The agent may not put a file \
    on a board (add_image) nor write one (export, render with output); render without output is allowed. Tell the user.";

pub fn folder_discovery(dir: &Path) -> PathBuf {
    dir.join(FOLDER_DISCOVERY)
}

/// Discovery file of a board served alone.
pub fn board_discovery(board: &Path) -> PathBuf {
    beside(board, ".live.json")
}

/// The local server of a served board or folder: its port, its token and its discovery file, removed when dropped.
#[derive(Debug)]
pub struct AgentLink {
    listener: Listener,
    /// Refused tokens already said, and when.
    said: u64,
    said_at: Option<u64>,
}

impl AgentLink {
    /// Opens a port on 127.0.0.1 with a new token and publishes both in `discovery`, which only its owner can read (Unix; elsewhere
    /// the rights of the folder apply).
    ///
    /// # Errors
    /// When the port cannot be opened, or the file cannot be written or is not an ordinary one.
    pub fn start(discovery: PathBuf) -> Result<Self> {
        plain_or_absent(&discovery)?;
        let what = format!("cannot write {}", discovery.display());
        let listener = Listener::start(discovery, random_token(&mut OsEntropy)?, SETTINGS, || {}).context(what)?;
        Ok(Self { listener, said: 0, said_at: None })
    }

    /// One turn: runs at most one waiting request, so that the guests are served between two calls. Returns the lines for the log.
    pub(crate) fn pump(&mut self, now: u64, run: impl FnOnce(&str, &Value) -> (Reply, Vec<String>)) -> Vec<String> {
        let mut log = Vec::new();
        let refused = self.listener.refused();
        if refused > self.said && self.said_at.is_none_or(|at| now.saturating_sub(at) >= SAY_REFUSED_MS) {
            log.push(format!("agent: {} request(s) with a wrong token were refused", refused - self.said));
            (self.said, self.said_at) = (refused, Some(now));
        }
        // those whose sender gave up are dropped without being run
        while let Some(request) = self.listener.try_recv() {
            if request.claim() {
                let (reply, lines) = run(&request.tool, &request.args);
                log.extend(lines);
                request.answer(reply);
                break;
            }
        }
        log
    }
}

/// What the agent's calls keep about one board.
#[derive(Debug, Default)]
pub(crate) struct BoardAgent {
    /// Reference of `board_changes`.
    /// One for the agent of this machine and one for the remote one: each is told what the users changed since its own last look.
    trackers: [Option<Snapshot>; 2],
    /// What the guests are still to be shown: action, objects, middle of them.
    pub(crate) shown: Vec<(String, Vec<Id>, Option<Pt>)>,
    session: Option<Session>,
    /// The last restore point written, and the revision of the board it holds.
    point: Option<(u64, Point)>,
}

/// Changes of the agent that follow each other closely.
#[derive(Debug)]
struct Session {
    /// The point holding the board as it was before the first of them: never removed to make room while the session lasts.
    first: Point,
    last: u64,
}

impl BoardAgent {
    /// Writes a restore point when a call that changes the board needs one: at the start of a session, and before anything is
    /// deleted. `now` is the loop's clock, `time` the time of day.
    fn protect(&mut self, ed: &Editor, home: &Path, now: u64, time: u64, deletes: bool) -> Result<()> {
        let running = self.session.as_ref().filter(|s| now.saturating_sub(s.last) < SESSION_MS).map(|s| s.first.clone());
        if running.is_none() || deletes {
            // a board unchanged since the last point is held already: calls that fail do not fill the room with copies
            let held = self.point.as_ref().filter(|(revision, point)| *revision == ed.revision() && point.path.is_file()).map(|(_, p)| p.clone());
            let point = match held {
                Some(point) => point,
                None => points::write(home, &ed.doc, time, running.as_ref())?,
            };
            self.point = Some((ed.revision(), point.clone()));
            self.session = Some(Session { first: running.unwrap_or(point), last: now });
        } else if let Some(session) = &mut self.session {
            session.last = now;
        }
        Ok(())
    }
}

/// Whether the call may change the board.
pub(crate) fn changes(tool: &str, args: &Value) -> bool {
    known(tool) && !is_look_tool(tool) && tool != "save_board" && !(tool == "manage_pages" && args["action"] == "list")
}

/// Whether the call may delete something that is there.
fn deletes(tool: &str, args: &Value) -> bool {
    match tool {
        "delete_object" => true,
        // anything but the two harmless actions, as written: in a batch the action may be a reference to a guest's text
        "manage_pages" => !matches!(args["action"].as_str(), Some("list" | "rename")),
        "batch" => args["operations"].as_array().is_some_and(|operations| {
            operations.iter().any(|operation| {
                let name = operation["tool"].as_str().unwrap_or_default();
                deletes(name.strip_prefix("inkboard_").unwrap_or(name), &operation["args"])
            })
        }),
        _ => false,
    }
}

/// Sends what the agent did to the guests; after the poll that relayed the change, so that the objects are there.
pub(crate) fn show(host: &mut inkboard_host::SessionHost, board: &mut BoardAgent) {
    for (action, targets, at) in std::mem::take(&mut board.shown) {
        host.send_agent(NAME.to_owned(), action, targets, at);
    }
}

/// Whether `tool` is one `inkboard-mcp` has: nothing else of a request goes into the log.
pub(crate) fn known(tool: &str) -> bool {
    static NAMES: OnceLock<HashSet<String>> = OnceLock::new();
    NAMES.get_or_init(|| inkboard_mcp::tools::list().iter().filter_map(|t| t["name"].as_str().map(str::to_owned)).collect()).contains(tool)
}

/* ------------------------------------------------------------------------------------------------------ the remote agent */

/// What the remote agent never gets: it has no file system, and a server saves by itself.
const NEVER_REMOTE: [&str; 3] = ["export", "save_board", "add_image"];

/// Whether `key` is a way to name a file of the machine, anywhere in `args`.
fn names_a_file(args: &Value) -> bool {
    match args {
        Value::Object(map) => {
            map.iter().any(|(key, value)| (matches!(key.as_str(), "output" | "source" | "data_base64") && !value.is_null()) || names_a_file(value))
        }
        Value::Array(items) => items.iter().any(names_a_file),
        _ => false,
    }
}

/// Whether `tools/list` shows `tool` to the remote agent: nothing that names a file, and in read-only mode only the tools that look.
fn remote_listed(tool: &str, read_only: bool) -> bool {
    known(tool) && !NEVER_REMOTE.contains(&tool) && (!read_only || is_look_tool(tool))
}

/// Whether the remote agent may make this call: only with a tool it is shown, without a way to name a file, and for a `batch` only with
/// operations it could call on their own.
pub(crate) fn remote_allowed(tool: &str, args: &Value, read_only: bool) -> bool {
    if !remote_listed(tool, read_only) || names_a_file(args) {
        return false;
    }
    tool != "batch"
        || args["operations"].as_array().is_some_and(|operations| {
            operations.iter().all(|operation| {
                let name = operation["tool"].as_str().unwrap_or_default();
                remote_allowed(name.strip_prefix("inkboard_").unwrap_or(name), &operation["args"], false)
            })
        })
}

/// `tools/list` for the remote agent: the tools it may call, and for `render` without the way to write a file.
pub(crate) fn remote_tools(read_only: bool) -> Vec<Value> {
    inkboard_mcp::tools::list()
        .into_iter()
        .filter(|tool| tool["name"].as_str().is_some_and(|name| remote_listed(name, read_only)))
        .map(|mut tool| {
            if let Some(properties) = tool.pointer_mut("/inputSchema/properties").and_then(Value::as_object_mut) {
                properties.remove("output");
            }
            tool
        })
        .collect()
}

/// A line of the log: the tool and the board, never an argument, a text or a token.
fn line(tool: &str, id: &str, outcome: &str) -> String {
    let tool = if known(tool) { tool } else { "unknown tool" };
    format!("agent: {tool} on {id}{outcome}")
}

/// Whether the call reads or writes a file of the machine.
fn refused_here(tool: &str, args: &Value) -> bool {
    touches_local_files(tool, args) || (tool == "render" && args.get("output").is_some_and(|v| !v.is_null()))
}

impl Server {
    /// Takes the agent's calls from `link`, one per [`Server::step`].
    pub fn attach_agent(&mut self, link: AgentLink) {
        self.link = Some(link);
    }

    pub(crate) fn pump_agent(&mut self, now: u64) -> Vec<String> {
        let Some(mut link) = self.link.take() else { return Vec::new() };
        let log = link.pump(now, |tool, args| self.agent_call(tool, args, now));
        self.link = Some(link);
        log
    }

    /// A call of the agent on this board served alone: `path` is optional, and another file than the board is left to
    /// `inkboard-mcp`'s file mode. Returns the answer and the lines for the log.
    pub fn agent_call(&mut self, tool: &str, args: &Value, now: u64) -> (Reply, Vec<String>) {
        if let Some(path) = args.get("path").and_then(Value::as_str) {
            let path = Path::new(path);
            // relative to which folder, the agent's or ours, cannot be known
            if !path.is_absolute() {
                return (Reply::Err(crate::folder::RELATIVE.to_owned()), Vec::new());
            }
            if !self.holds(path) {
                return (Reply::OtherFile, Vec::new());
            }
        }
        self.agent_run(tool, args, now, false)
    }

    /// Whether `path` is the file of this board, or the one it is saved to since another program changed that one.
    pub(crate) fn holds(&self, path: &Path) -> bool {
        inkboard_mcp::live::same_file(path, &self.home) || inkboard_mcp::live::same_file(path, self.saver.path())
    }

    /// Runs a call already found to be for this board.
    pub(crate) fn agent_run(&mut self, tool: &str, args: &Value, now: u64, remote: bool) -> (Reply, Vec<String>) {
        if tool == "__status" {
            // polled by inkboard-mcp for resource notifications: not worth a line
            return (Reply::Ok(status(self.ed.revision(), Some(&self.home), &[])), Vec::new());
        }
        let id = self.home.file_stem().map_or_else(String::new, |s| s.to_string_lossy().into_owned());
        if refused_here(tool, args) {
            return (Reply::Err(REFUSED.to_owned()), vec![line(tool, &id, " (refused)")]);
        }
        let mut log = vec![line(tool, &id, "")];
        let protected = if changes(tool, args) { self.agent.protect(&self.ed, &self.home, now, self.wall.seconds(), deletes(tool, args)) } else { Ok(()) };
        let reply = match protected {
            Err(why) => Reply::Err(format!("refused: no restore point could be written, so nothing was changed ({why:#}). Tell the user.")),
            Ok(()) if tool == "save_board" => self.agent_save(&mut log),
            Ok(()) => self.agent_apply(tool, args, remote),
        };
        if matches!(reply, Reply::Err(_)) {
            log[0] = line(tool, &id, " (failed)");
        }
        (reply, log)
    }

    fn agent_save(&mut self, log: &mut Vec<String>) -> Reply {
        match self.saver.flush(&self.ed) {
            Ok(Saved::Gone) => Reply::Err(crate::folder::GONE.to_owned()),
            Ok(saved) => {
                log.extend(report(saved));
                Reply::Ok(json!({"saved": true, "path": self.saver.path().display().to_string()}))
            }
            Err(why) => Reply::Err(why),
        }
    }

    fn agent_apply(&mut self, tool: &str, args: &Value, remote: bool) -> Reply {
        // as in file mode: without `page`, the first one, whatever the previous call looked at
        if let Some(first) = self.ed.doc.pages.first() {
            self.ed.current = first.id.clone();
        }
        let mut value = match apply(&mut self.ed, tool, args, &mut self.agent.trackers[usize::from(remote)]) {
            Ok(value) => value,
            // an aborted batch quotes the results it had, with what guests wrote
            Err(e) if tool == "batch" => return Reply::Err(format!("{e}\n{UNTRUSTED_TEXT}")),
            Err(e) => return Reply::Err(e),
        };
        let touched = steps(tool, args, &value, self.ed.page());
        self.agent.shown.push(relayed(tool, is_look_tool(tool), touched.iter().flatten()));
        mark_authors(&mut value, &|id| self.host.guest_author_of(&Id(id.to_owned())));
        if let Some(map) = value.as_object_mut() {
            // anybody with a link writes here, now or before this start: said whether or not a guest is known to have
            map.insert("untrusted_text".to_owned(), json!(UNTRUSTED_TEXT));
            if tool == "describe_board" || tool == "board_changes" {
                map.insert("live".to_owned(), json!(true));
                map.insert("selection".to_owned(), json!([]));
            }
        }
        Reply::Ok(value)
    }
}
