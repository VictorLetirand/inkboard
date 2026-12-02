//! Every board of a folder, served from one process: one listener and one network identity, and for each board its own keys, links,
//! session, file and lock. Only the ordinary files of the folder itself are served. The loop is the caller's, with its clock, and so
//! is the network: everything here runs on a simulated one.

use crate::agent::{AgentLink, Reply as AgentReply};
use crate::router::{Inbox, Router};
use crate::save::{self, Saved};
use crate::state::{BoardState, OtherBoard, ServerState, beside, lock, lock_file, write_private};
use crate::{BoardLink, Options, Server, board_links, links_text, open_board, report};
use anyhow::{Context, Result, anyhow, bail};
use inkboard_core::model::Document;
use inkboard_core::serial::{self, LoadError, NATIVE_EXT};
use inkboard_host::names::is_hidden;
use inkboard_host::{HostAddress, HostTransport};
use inkboard_session::snapshot::MAX_ASSEMBLY_BYTES;
use inkboard_session::transport::Connection;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::ffi::OsString;
use std::fmt;
use std::fs::{File, OpenOptions};
use std::io::{ErrorKind, Write as _};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::SystemTime;

/// Longest board identifier, in characters.
pub const MAX_ID_CHARS: usize = 100;
/// Boards served at most, unless said otherwise.
pub const DEFAULT_MAX_BOARDS: usize = 50;
/// The folder is looked at again this often.
pub const SCAN_MS: u64 = 5_000;
/// A board absent for this long loses its links; a shorter absence changes nothing.
pub const ABSENCE_MS: u64 = 5 * 60 * 1_000;
/// Whatever was counted before this run, the links of a missing board are not ended before this run has itself seen it missing for
/// this long: the time of day alone may be wrong.
pub const OWN_ABSENCE_MS: u64 = 60 * 1_000;
/// The identity, the relay and the number of starts of a served folder. **Secret**.
pub const SERVER_FILE: &str = ".inkboard-server.json";
/// Lets one server only serve a folder.
pub const LOCK_FILE: &str = ".inkboard-server.lock";
/// Where the changes that could not go into a removed board file are kept: `.inkboard-server/removed/`.
pub const KEPT_DIR: &str = ".inkboard-server";
/// Longest identifier, in bytes, kept in the name of a file of `removed/` (file systems limit names to 255 bytes).
const KEPT_ID_BYTES: usize = 150;
/// How the `.links` file of a folder says to end its links. No name and no path in it: whatever a board is called, pasting any of
/// this into a shell runs nothing of its choosing.
const HOW_TO_END: &str =
    "To end them, stop the server and start it again with --new-links followed by the name of this board, or with --new-links --all for every board.";

const NEEDS_PATH: &str = "missing \"path\": this server serves a folder, give the .inkboard file of the board";
const NOT_SERVED: &str = "this path is in the served folder but is not served: refused names, boards over --max-boards, files of sub-folders and missing \
    files are not (a board just created is served within 5 seconds)";
pub(crate) const RELATIVE: &str = "\"path\" must be absolute (run inkboard-mcp with --root)";
pub(crate) const GONE: &str = "this board's file was removed from the folder";

/// Whether `path` is in `dir`, or cannot be told not to be.
fn is_inside(dir: &Path, path: &Path) -> bool {
    let Ok(dir) = dir.canonicalize() else { return true };
    // where the path leads, and where its entry is (a link in the folder that leads out is still in it)
    [Some(path), path.parent()].into_iter().flatten().any(|p| {
        let Some((base, real)) = p.ancestors().find_map(|a| Some((a, a.canonicalize().ok()?))) else { return true };
        let Ok(rest) = p.strip_prefix(base) else { return true };
        // `..` after a folder that does not exist could lead anywhere
        !rest.components().all(|c| matches!(c, std::path::Component::Normal(_))) || real.join(rest).starts_with(&dir)
    })
}

/* ------------------------------------------------------------------------------------------------------------- identifiers */

/// Why a file name does not make a board identifier.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BadId {
    Empty,
    TooLong,
    /// A forbidden or invisible character.
    Character,
    /// A dot or a space at the start or the end.
    Edge,
    /// A device name of Windows.
    Reserved,
}

impl fmt::Display for BadId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => f.write_str("the name is empty"),
            Self::TooLong => write!(f, "the name is longer than {MAX_ID_CHARS} characters"),
            Self::Character => f.write_str("the name holds a character that is not allowed (\\ / : * ? \" < > |, control or invisible)"),
            Self::Edge => f.write_str("the name starts or ends with a dot or a space"),
            Self::Reserved => f.write_str("the name is reserved by Windows"),
        }
    }
}

impl std::error::Error for BadId {}

/// Whether `id` may name a board: the file `<id>.inkboard` of a served folder. The composed and decomposed forms of an accented
/// letter are two different names.
///
/// # Errors
/// What is wrong with it.
pub fn check_id(id: &str) -> Result<(), BadId> {
    if id.is_empty() {
        return Err(BadId::Empty);
    }
    if id.chars().count() > MAX_ID_CHARS {
        return Err(BadId::TooLong);
    }
    // of the white space only the plain space is a character one can see for what it is
    if id.chars().any(|c| "\\/:*?\"<>|".contains(c) || is_hidden(c) || (c.is_whitespace() && c != ' ')) {
        return Err(BadId::Character);
    }
    if id.starts_with(['.', ' ']) || id.ends_with(['.', ' ']) {
        return Err(BadId::Edge);
    }
    if is_reserved(id) {
        return Err(BadId::Reserved);
    }
    Ok(())
}

/// Windows takes `CON`, `con.v2` or `CON .old` for the console, whatever follows the first dot.
fn is_reserved(id: &str) -> bool {
    let stem = id.split('.').next().unwrap_or(id).trim_end_matches(' ').to_ascii_uppercase();
    if matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$") {
        return true;
    }
    let mut rest = stem.strip_prefix("COM").or_else(|| stem.strip_prefix("LPT")).unwrap_or_default().chars();
    matches!(rest.next(), Some('0'..='9' | '¹' | '²' | '³')) && rest.next().is_none()
}

/// What two identifiers that differ only by their case share.
#[must_use]
pub fn fold_id(id: &str) -> String {
    id.to_uppercase().to_lowercase()
}

fn board_path(dir: &Path, id: &str) -> PathBuf {
    dir.join(format!("{id}.{NATIVE_EXT}"))
}

/* ----------------------------------------------------------------------------------------------------------------- listing */

enum Found {
    Board(String),
    /// Something that is never served, and why.
    Ignored(String),
}

struct Listing {
    /// In the order of the identifiers (a name before the longer ones that start with it), then of the other names.
    entries: Vec<(OsString, Found)>,
    /// `false` when something could not be looked at: then nothing is concluded from what is missing.
    complete: bool,
}

/// What the folder holds. Only ordinary files of the folder itself make boards: links are not followed.
fn list(dir: &Path) -> std::io::Result<Listing> {
    let mut listing = Listing { entries: Vec::new(), complete: true };
    for entry in std::fs::read_dir(dir)? {
        let Ok(entry) = entry else {
            listing.complete = false;
            continue;
        };
        let name = entry.file_name();
        let kind = match std::fs::symlink_metadata(entry.path()) {
            Ok(found) => found.file_type(),
            Err(e) => {
                listing.complete &= e.kind() == ErrorKind::NotFound;
                continue;
            }
        };
        let board_like = name.to_string_lossy().to_lowercase().ends_with(".inkboard");
        let found = if kind.is_symlink() {
            Found::Ignored("symbolic links are not served".to_owned())
        } else if kind.is_dir() {
            if name == KEPT_DIR {
                continue;
            }
            Found::Ignored("sub-folders are not served".to_owned())
        } else if !board_like {
            continue;
        } else if !kind.is_file() {
            Found::Ignored("it is not an ordinary file".to_owned())
        } else {
            match name.to_str().map(|n| n.strip_suffix(".inkboard")) {
                None => Found::Ignored("the name is not valid text".to_owned()),
                Some(None) => Found::Ignored("the extension must be written .inkboard".to_owned()),
                Some(Some(id)) => match check_id(id) {
                    Ok(()) => Found::Board(id.to_owned()),
                    Err(why) => Found::Ignored(why.to_string()),
                },
            }
        };
        listing.entries.push((name, found));
    }
    // not the order of the file names: there "a - copy.inkboard" comes before "a.inkboard", and the copy would take its links
    listing.entries.sort_by_cached_key(|(name, found)| match found {
        Found::Board(id) => (id.clone(), name.clone()),
        Found::Ignored(_) => (name.to_string_lossy().into_owned(), name.clone()),
    });
    Ok(listing)
}

/// A file the server reads or writes by itself must be an ordinary one: a link planted there would lead elsewhere.
pub(crate) fn plain_or_absent(path: &Path) -> Result<()> {
    match std::fs::symlink_metadata(path) {
        Ok(found) if found.is_file() => Ok(()),
        Ok(_) => bail!("{} is not an ordinary file (links are not followed)", path.display()),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e).with_context(|| format!("cannot look at {}", path.display())),
    }
}

/* ------------------------------------------------------------------------------------------------------------- the folder */

/// Whose links to renew.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Revoke {
    Boards(Vec<String>),
    All,
}

/// A folder taken by this server: locked against another one, its identity read. Nothing of it was served yet.
pub struct Folder {
    dir: PathBuf,
    /// Written when serving starts: the caller updates the relay and the count of starts once the network is up.
    pub state: ServerState,
    _lock: File,
}

impl fmt::Debug for Folder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Folder").field("dir", &self.dir).field("state", &self.state).finish_non_exhaustive()
    }
}

impl Folder {
    /// Takes `dir`.
    ///
    /// # Errors
    /// When it is not a folder, cannot be written, is served already, or its identity file cannot be read: nothing is then made
    /// again.
    pub fn open(dir: &Path) -> Result<Self> {
        if !std::fs::metadata(dir).with_context(|| format!("cannot open {}", dir.display()))?.is_dir() {
            bail!("{} is not a folder", dir.display());
        }
        let lock_path = dir.join(LOCK_FILE);
        plain_or_absent(&lock_path)?;
        let lock = lock_file(&lock_path, dir)?;
        // the lock file may be there already: this tells that files can still be made
        // a name of its own: in a container the process has the same number at every start
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        let probe = dir.join(format!("{KEPT_DIR}.{}-{nanos}.probe", std::process::id()));
        OpenOptions::new().write(true).create_new(true).open(&probe).with_context(|| format!("cannot write in {}", dir.display()))?;
        std::fs::remove_file(&probe).with_context(|| format!("cannot write in {}", dir.display()))?;
        let state_path = dir.join(SERVER_FILE);
        plain_or_absent(&state_path)?;
        let state = ServerState::load_or_fresh(&state_path)?;
        Ok(Self { dir: dir.to_owned(), state, _lock: lock })
    }

    /// Writes the identity file: before any link is written, so that a link always names an identity that was kept.
    ///
    /// # Errors
    /// The I/O error.
    fn save(&self) -> Result<()> {
        self.state.save(&self.dir.join(SERVER_FILE))
    }

    /// New link keys for the boards named, or for all (their former links stop working), written at once. To call before serving.
    /// Returns the lines for the log.
    ///
    /// # Errors
    /// When a board named does not exist, or its state cannot be read (nothing is then written for any), or when a state cannot
    /// be written.
    pub fn new_links(&self, which: &Revoke) -> Result<Vec<String>> {
        let listing = list(&self.dir).with_context(|| format!("cannot list {}", self.dir.display()))?;
        let boards: BTreeSet<String> = listing.entries.iter().filter_map(|(_, f)| if let Found::Board(id) = f { Some(id.clone()) } else { None }).collect();
        let ids: BTreeSet<String> = match which {
            Revoke::Boards(ids) => ids.iter().cloned().collect(),
            // also the states left by boards that were removed: their links would work again if the file came back
            Revoke::All => boards.iter().cloned().chain(state_ids(&self.dir)?).collect(),
        };
        let mut log = Vec::new();
        let mut renewed = Vec::new();
        for id in &ids {
            match self.renewed(id, &boards) {
                Ok(Some(board)) => renewed.push((id, board)),
                Ok(None) => log.push(format!("[{id}] had no links yet")),
                // a board that is not served has no working link: it does not stop the others
                Err(why) if *which == Revoke::All => log.push(format!("[{id}] ERROR: links not renewed: {why:#}")),
                Err(why) => return Err(why.context(format!("no new links for {id:?}"))),
            }
        }
        for (id, (path, state, _lock)) in renewed {
            state.save(&beside(&path, ".serve"))?;
            // the old links must not be taken for the new ones, should the board not be served
            let _ = std::fs::remove_file(beside(&path, ".links"));
            log.push(format!("[{id}] new link keys: the links given before no longer work"));
        }
        Ok(log)
    }

    /// The state of `id` with new keys, not written yet, and the lock of the board. `None` when it has no state yet.
    fn renewed(&self, id: &str, boards: &BTreeSet<String>) -> Result<Option<(PathBuf, BoardState, File)>> {
        check_id(id)?;
        let path = board_path(&self.dir, id);
        let serve = beside(&path, ".serve");
        plain_or_absent(&serve)?;
        plain_or_absent(&beside(&path, ".lock"))?;
        if !boards.contains(id) && !serve.exists() {
            bail!("there is no board of that name in {}", self.dir.display());
        }
        let lock = lock(&path)?;
        let Some(mut state) = BoardState::load(&serve, id)? else { return Ok(None) };
        state.new_links()?;
        Ok(Some((path, state, lock)))
    }
}

/* ------------------------------------------------------------------------------------------------------------- the server */

/// The time of day, in seconds since 1970. Unlike the clock of the loop it goes on while the server is stopped, and it may be set
/// backwards or forwards at any moment.
#[derive(Clone)]
pub struct WallClock(Rc<dyn Fn() -> u64>);

impl WallClock {
    #[must_use]
    pub fn new(seconds: impl Fn() -> u64 + 'static) -> Self {
        Self(Rc::new(seconds))
    }

    /// The clock of the machine.
    #[must_use]
    pub fn system() -> Self {
        Self::new(|| std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs()))
    }

    pub(crate) fn seconds(&self) -> u64 {
        (self.0)()
    }
}

impl fmt::Debug for WallClock {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "WallClock({})", self.seconds())
    }
}

#[derive(Clone, Debug)]
pub struct FolderOptions {
    /// Name of the server in the list of participants.
    pub name: String,
    /// Guests present at once on one board, at most.
    pub max_guests: usize,
    /// Boards served at once, at most.
    pub max_boards: usize,
    /// How guests reach the server: written in every link.
    pub address: HostAddress,
    /// Web page the browser links open.
    pub web_page: String,
    /// Only used to count, across restarts, how long a board has been absent.
    pub wall: WallClock,
    /// Tests only: reproducible randomness.
    pub entropy_seed: Option<u64>,
}

/// A board of the folder that this server holds.
struct Entry {
    path: PathBuf,
    state: BoardState,
    /// The document and its session, from the first connection on; never unloaded before the end.
    server: Option<Server>,
    inbox: Inbox,
    /// The `.links` file is still to be written.
    links_due: bool,
    /// The `.serve` file holds older keys than we serve with.
    state_due: bool,
    /// Why the board could not be loaded, said once.
    trouble: Option<String>,
    /// The file as it was when its content could not be read as a board: it is not read again before it changes, since reading a
    /// large file for every guest who tries would hold all the other boards.
    unreadable: Option<Stamp>,
    /// Why its files could not be written, said once.
    write_trouble: Option<String>,
    _lock: File,
}

/// Changes of a removed board, still to be written in `removed/`.
struct Kept {
    id: String,
    doc: Document,
}

/// A board whose file is missing while its state file is there.
struct Absence {
    /// Time of day when it was first seen missing, as recorded in its state file.
    since: u64,
    /// When its links end, on the clock of the loop.
    ends: u64,
}

/// The identifiers that have a state file in `dir`.
fn state_ids(dir: &Path) -> std::io::Result<Vec<String>> {
    let mut ids = Vec::new();
    for entry in std::fs::read_dir(dir)? {
        if let Some(id) = entry?.file_name().to_str().and_then(|n| n.strip_suffix(".inkboard.serve"))
            && check_id(id).is_ok()
        {
            ids.push(id.to_owned());
        }
    }
    ids.sort();
    Ok(ids)
}

/// One board as the registry shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BoardInfo {
    pub id: String,
    /// Name of the document, known once the board is loaded.
    pub name: Option<String>,
    /// Guests connected now.
    pub guests: usize,
    pub loaded: bool,
}

/// What the owner of the registry can be asked, between two turns of its loop.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Request {
    List,
    /// A new empty board.
    Create(String),
    /// New links for a board, at once.
    NewLinks(String),
    /// The links of a board as they are now.
    Links(String),
    /// A new board holding a document sent to the server.
    Import(String, Imported),
    /// A call of the remote agent (`--mcp-http`).
    Tool(RemoteCall),
}

/// A call of the remote agent, as it came: whether it is allowed and which board it is for are looked at by the loop that owns them.
#[derive(Clone, PartialEq, Eq)]
pub struct RemoteCall {
    pub tool: String,
    pub args: serde_json::Value,
    /// The server was started with `--mcp-read-only`.
    pub read_only: bool,
}

/// Never shows the arguments: they hold what the agent writes.
impl fmt::Debug for RemoteCall {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RemoteCall").field("read_only", &self.read_only).finish_non_exhaustive()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reply {
    Boards(Vec<BoardInfo>),
    Links(Vec<BoardLink>),
    Done,
    /// The answer to a call of the remote agent: what the tool gave, or why it was refused or failed.
    Tool(Result<serde_json::Value, String>),
}

/// A board sent to the server, already read and written again: only what this server understands of it is kept. Reading is done by
/// whoever receives the file, so that a large one does not hold the loop of the boards.
#[derive(Clone, PartialEq, Eq)]
pub struct Imported(String);

/// Never shows what the board holds.
impl fmt::Debug for Imported {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Imported({} bytes)", self.0.len())
    }
}

impl Imported {
    /// # Errors
    /// When `bytes` is not a board this version can read, or is too large for a session. The message quotes nothing of the file.
    pub fn read(bytes: &[u8]) -> Result<Self> {
        let text = std::str::from_utf8(bytes).map_err(|_| anyhow!("the file is not UTF-8 text"))?;
        let doc = serial::from_json(text).map_err(|e| match e {
            LoadError::TooNew(version) => anyhow!("the board was written by a newer version (v{version})"),
            _ => anyhow!("the file is not a board that can be read"),
        })?;
        let written = serial::to_json(&doc, false);
        if written.len() > MAX_ASSEMBLY_BYTES {
            bail!("the board is too large to be shared");
        }
        Ok(Self(written))
    }
}

pub struct FolderServer {
    folder: Folder,
    options: FolderOptions,
    router: Router,
    boards: BTreeMap<String, Entry>,
    /// What was last said about a file that is not served, so that it is said once.
    said: BTreeMap<OsString, String>,
    /// Files our savers moved to because another program changed a board file: not boards of their own while we run.
    asides: HashSet<PathBuf>,
    kept: Vec<Kept>,
    absent: BTreeMap<String, Absence>,
    /// Boards (folded identifiers) whose file this run has seen: what their state file says of an absence is older than that, and
    /// not believed, whether or not it could be cleared.
    present: HashSet<String>,
    /// `.links` files written since the caller last asked.
    written: Vec<(String, PathBuf)>,
    next_scan: u64,
    /// The time of the last turn, for the calls that come from the home page's thread.
    now: u64,
    /// Where the calls of an agent come from.
    link: Option<AgentLink>,
}

/// Counts only: the sessions hold secrets and the boards' content.
impl fmt::Debug for FolderServer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FolderServer")
            .field("boards", &self.boards.len())
            .field("loaded", &self.boards.values().filter(|b| b.server.is_some()).count())
            .field("router", &self.router)
            .finish_non_exhaustive()
    }
}

/// The board whose keys open `frame`: the current ones of every board first, then those a session has revoked.
fn owner(boards: &BTreeMap<String, Entry>, frame: &[u8]) -> Option<String> {
    boards
        .iter()
        .find(|(_, b)| b.state.keys.open_first(frame).is_ok())
        .or_else(|| boards.iter().find(|(_, b)| b.server.as_ref().is_some_and(|s| s.host.opens(frame))))
        .map(|(id, _)| id.clone())
}

/// Why a board file cannot be served, without quoting anything it holds (the errors of the parser do).
fn unreadable(error: &anyhow::Error) -> String {
    match error.downcast_ref::<LoadError>() {
        Some(LoadError::TooNew(version)) => format!("the board was written by a newer version (v{version})"),
        Some(_) => "the file is not a board that can be read".to_owned(),
        None => error.downcast_ref::<std::io::Error>().map_or_else(|| "the file cannot be opened".to_owned(), |e| format!("the file cannot be read: {e}")),
    }
}

/// Whether the content of the file is what is wrong: reading it again is then useless until it changes.
fn content_is_wrong(error: &anyhow::Error) -> bool {
    error.downcast_ref::<LoadError>().is_some() || error.downcast_ref::<std::io::Error>().is_some_and(|e| e.kind() == ErrorKind::InvalidData)
}

/// What tells that a file changed without reading it: its size and modification time.
type Stamp = (u64, SystemTime);

fn stamp(path: &Path) -> Option<Stamp> {
    let found = std::fs::symlink_metadata(path).ok()?;
    Some((found.len(), found.modified().ok()?))
}

/// `20261127-101500`, in universal time.
pub(crate) fn date_stamp(seconds: u64) -> String {
    let (days, rest) = (seconds / 86_400, seconds % 86_400);
    // the civil calendar from a count of days (Howard Hinnant's method), for dates after 1970
    let shifted = days + 719_468;
    let (era, in_era) = (shifted / 146_097, shifted % 146_097);
    let year_of_era = (in_era - in_era / 1_460 + in_era / 36_524 - in_era / 146_096) / 365;
    let in_year = in_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let from_march = (5 * in_year + 2) / 153;
    let day = in_year - (153 * from_march + 2) / 5 + 1;
    let month = if from_march < 10 { from_march + 3 } else { from_march - 9 };
    let year = year_of_era + era * 400 + u64::from(month <= 2);
    format!("{year:04}{month:02}{day:02}-{:02}{:02}{:02}", rest / 3_600, rest % 3_600 / 60, rest % 60)
}

/// `base/parts[0]/parts[1]...`, each made if need be and each a real folder: a link planted there would lead elsewhere.
pub(crate) fn make_folders(base: &Path, parts: &[&str]) -> std::io::Result<PathBuf> {
    let mut folder = base.to_owned();
    for part in parts {
        folder.push(part);
        match std::fs::symlink_metadata(&folder) {
            Ok(found) if found.is_dir() => {}
            Ok(_) => return Err(std::io::Error::other(format!("{} is not a folder", folder.display()))),
            Err(e) if e.kind() == ErrorKind::NotFound => std::fs::create_dir(&folder)?,
            Err(e) => return Err(e),
        }
    }
    Ok(folder)
}

/// Writes the changes of a removed board to `<folder>/.inkboard-server/removed/<id>-<date>.inkboard`, never over another file. The
/// served folder itself is not made again if it is gone.
fn keep(dir: &Path, kept: &Kept) -> std::io::Result<PathBuf> {
    let folder = make_folders(dir, &[KEPT_DIR, "removed"])?;
    let mut id = kept.id.as_str();
    while id.len() > KEPT_ID_BYTES {
        let mut shorter = id.chars();
        shorter.next_back();
        id = shorter.as_str();
    }
    let seconds = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let stem = format!("{id}-{}", date_stamp(seconds));
    let mut path = folder.join(format!("{stem}.{NATIVE_EXT}"));
    let mut n = 1u32;
    while std::fs::symlink_metadata(&path).is_ok() {
        n += 1;
        path = folder.join(format!("{stem}-{n}.{NATIVE_EXT}"));
    }
    save::write_board(&kept.doc, &path)?;
    Ok(path)
}

impl FolderServer {
    /// Serves the boards of `folder` to whoever connects on `listener`. Returns the lines for the log of the first look.
    ///
    /// # Errors
    /// When the identity file cannot be written or the folder cannot be listed: nothing is served.
    pub fn start(folder: Folder, options: FolderOptions, listener: Box<dyn HostTransport>, now: u64) -> Result<(Self, Vec<String>)> {
        folder.save()?;
        list(&folder.dir).with_context(|| format!("cannot list {}", folder.dir.display()))?;
        let mut server = Self {
            folder,
            options,
            router: Router::new(listener),
            boards: BTreeMap::new(),
            said: BTreeMap::new(),
            asides: HashSet::new(),
            kept: Vec::new(),
            absent: BTreeMap::new(),
            present: HashSet::new(),
            written: Vec::new(),
            next_scan: 0,
            now: 0,
            link: None,
        };
        let mut log = Vec::new();
        server.scan(now, &mut log);
        Ok((server, log))
    }

    /// The registry: what is served.
    #[must_use]
    pub fn boards(&self) -> Vec<BoardInfo> {
        self.boards
            .iter()
            .map(|(id, b)| BoardInfo {
                id: id.clone(),
                name: b.server.as_ref().map(|s| s.document().name.clone()),
                guests: b.server.as_ref().map_or(0, |s| s.host.members().iter().filter(|m| m.connected).count()),
                loaded: b.server.is_some(),
            })
            .collect()
    }

    /// The `.links` files written since the last call, each with its board. Their content is **secret**.
    pub fn take_new_links(&mut self) -> Vec<(String, PathBuf)> {
        std::mem::take(&mut self.written)
    }

    /// One turn of the loop: look at the folder when it is time, hand the new connections to their boards, then one turn of each
    /// loaded board. Returns the lines for the log, each about a board starting with its identifier; they never hold a key, a link
    /// or anything of a board's content.
    pub fn step(&mut self, now: u64) -> Vec<String> {
        let mut log = Vec::new();
        self.now = now;
        if now >= self.next_scan {
            self.scan(now, &mut log);
        }
        let boards = &self.boards;
        for (id, connection) in self.router.poll(now, |frame| owner(boards, frame)) {
            self.deliver(&id, connection, &mut log);
        }
        if let Some(mut link) = self.link.take() {
            log.extend(link.pump(now, |tool, args| self.agent_call(tool, args, now)));
            self.link = Some(link);
        }
        let mut gone = Vec::new();
        for (id, board) in &mut self.boards {
            let Some(server) = &mut board.server else { continue };
            let (lines, file_gone) = server.turn(now);
            log.extend(lines.into_iter().map(|line| format!("[{id}] {line}")));
            if server.saver.path() != board.path && !self.asides.contains(server.saver.path()) {
                self.asides.insert(server.saver.path().to_owned());
            }
            if file_gone {
                gone.push(id.clone());
            }
        }
        for id in gone {
            self.retire(&id, now, &mut log);
        }
        log
    }

    /// Takes what already arrived and saves every board, then tells the guests the sessions are over, and only then releases the
    /// network: releasing waits for slow guests, and whoever asked us to stop may not wait that long. Returns the lines for the log
    /// and, when something could not be written, why.
    pub fn shutdown(mut self, now: u64) -> (Vec<String>, Result<()>) {
        // no more calls of the agent: who waits is told the server is stopping
        self.link = None;
        let mut log = Vec::new();
        let mut failed = Vec::new();
        let mut gone = Vec::new();
        for (id, board) in &mut self.boards {
            let Some(server) = &mut board.server else { continue };
            log.extend(server.receive(now).into_iter().map(|line| format!("[{id}] {line}")));
            match server.saver.flush(&server.ed) {
                Ok(Saved::Gone) => gone.push(id.clone()),
                Ok(saved) => log.extend(report(saved).map(|line| format!("[{id}] {line}"))),
                Err(why) => failed.push(format!("[{id}] {why}")),
            }
        }
        for id in gone {
            self.retire(&id, now, &mut log);
        }
        for kept in std::mem::take(&mut self.kept) {
            match keep(&self.folder.dir, &kept) {
                Ok(path) => log.push(format!("[{}] unsaved changes kept in {}", kept.id, path.display())),
                Err(why) => failed.push(format!("[{}] the changes of the removed board could not be kept: {why}", kept.id)),
            }
        }
        for board in std::mem::take(&mut self.boards).into_values() {
            if let Some(mut server) = board.server {
                server.host.stop();
            }
        }
        self.router.release();
        let result = if failed.is_empty() { Ok(()) } else { Err(anyhow!("{}", failed.join("; "))) };
        (log, result)
    }

    /// Takes the agent's calls from `link`, one per [`FolderServer::step`].
    pub fn attach_agent(&mut self, link: AgentLink) {
        self.link = Some(link);
    }

    /// A call of the agent: `path` names the board, which is loaded if nobody has joined it yet. A path outside the folder is left
    /// to `inkboard-mcp`'s file mode; anything else in the folder is an error, never that: it would write files under our feet.
    /// Returns the answer and the lines for the log.
    pub fn agent_call(&mut self, tool: &str, args: &serde_json::Value, now: u64) -> (AgentReply, Vec<String>) {
        self.call_as(tool, args, now, false)
    }

    /// [`FolderServer::agent_call`], for the agent of this machine (`remote` false) or the remote one, which each keep their own look.
    fn call_as(&mut self, tool: &str, args: &serde_json::Value, now: u64, remote: bool) -> (AgentReply, Vec<String>) {
        let refused = |why: &str| (AgentReply::Err(why.to_owned()), Vec::new());
        let Some(path) = args.get("path").and_then(serde_json::Value::as_str).map(Path::new) else {
            if tool == "__status" {
                let revision = self.boards.values().filter_map(|b| b.server.as_ref()).map(|s| s.ed.revision()).sum();
                return (AgentReply::Ok(inkboard_mcp::live::status(revision, None, &[])), Vec::new());
            }
            return refused(NEEDS_PATH);
        };
        if !path.is_absolute() {
            return refused(RELATIVE);
        }
        let found = self
            .boards
            .iter()
            .find(|(_, b)| inkboard_mcp::live::same_file(path, &b.path) || b.server.as_ref().is_some_and(|s| s.holds(path)))
            .map(|(id, _)| id.clone());
        let Some(id) = found else {
            return if is_inside(&self.folder.dir, path) { refused(NOT_SERVED) } else { (AgentReply::OtherFile, Vec::new()) };
        };
        let Some(mut board) = self.boards.remove(&id) else { return refused(NOT_SERVED) };
        let mut log = Vec::new();
        let reply = if !std::fs::symlink_metadata(&board.path).is_ok_and(|found| found.is_file()) {
            AgentReply::Err(GONE.to_owned())
        } else if tool == "__status" {
            let revision = board.server.as_ref().map_or(0, |s| s.ed.revision());
            AgentReply::Ok(inkboard_mcp::live::status(revision, Some(&board.path), &[]))
        } else {
            self.ensure_loaded(&id, &mut board, &mut log);
            match &mut board.server {
                Some(server) => {
                    let (reply, lines) = server.agent_run(tool, args, now, remote);
                    log.extend(lines);
                    reply
                }
                None => AgentReply::Err(board.trouble.clone().unwrap_or_else(|| "the file is not a board that can be read".to_owned())),
            }
        };
        self.boards.insert(id, board);
        (reply, log)
    }

    /// A call of the remote agent. It runs as the local agent's does, with the same refusals, restore points and marks on what guests
    /// wrote; what differs is that the agent names a board, never a path. The only line for the log says the tool (when it is one
    /// of ours), the board (when it exists) and whether it was done: no argument, text or token.
    fn remote_call(&mut self, call: &RemoteCall, log: &mut Vec<String>) -> Result<serde_json::Value, String> {
        let mut board = "(none)".to_owned();
        let outcome = self.remote_run(call, &mut board, log).map_err(|why| self.without_server_paths(why, &board, log));
        let tool = if crate::agent::known(&call.tool) { call.tool.as_str() } else { "unknown tool" };
        log.push(format!("mcp: {tool} on {board}: {}", if outcome.is_ok() { "ok" } else { "refused" }));
        outcome
    }

    /// What the remote agent is told of a failure: never a path of this server (the folder, a restore point, a state file). The detail
    /// goes to the log, which only the owner reads.
    fn without_server_paths(&self, why: String, board: &str, log: &mut Vec<String>) -> String {
        let dir = &self.folder.dir;
        let shown = |p: &Path| p.display().to_string().trim_start_matches(r"\\?\").to_lowercase();
        let places: Vec<String> =
            [Some(dir.clone()), std::path::absolute(dir).ok(), dir.canonicalize().ok()].into_iter().flatten().map(|p| shown(&p)).collect();
        let lower = why.to_lowercase().replace("\\\\?\\", "");
        if !places.iter().any(|place| !place.is_empty() && lower.contains(place.as_str())) {
            return why;
        }
        log.push(format!("mcp: detail on {board}: {why}"));
        if why.contains("no restore point could be written") {
            "refused: no restore point could be written, so nothing was changed. Tell the user.".to_owned()
        } else {
            "the server could not do it; the detail is in its log. Tell the user.".to_owned()
        }
    }

    fn remote_run(&mut self, call: &RemoteCall, shown: &mut String, log: &mut Vec<String>) -> Result<serde_json::Value, String> {
        const NOT_ALLOWED: &str = "this tool is not available to the remote agent";
        if !crate::agent::remote_allowed(&call.tool, &call.args, call.read_only) {
            return Err(NOT_ALLOWED.to_owned());
        }
        let name = call.args.get("path").and_then(serde_json::Value::as_str).ok_or("missing \"path\": the name of the board")?;
        // a name, never a path: what is left after the extension must be a valid board identifier, which has no separator, no
        // drive letter and no leading dot
        let id = name.strip_suffix(".inkboard").unwrap_or(name);
        check_id(id).map_err(|why| format!("\"path\" is the name of a board of the served folder, not a path ({why})"))?;
        // nor a name that looks like one of the files this server keeps beside the boards
        if ["inkboard", "serve", "links", "lock", "tmp", "json"].iter().any(|end| id.to_lowercase().ends_with(&format!(".{end}"))) {
            return Err("\"path\" is the name of a board, without an extension other than .inkboard".to_owned());
        }
        if call.tool == "create_board" {
            if call.args.get("overwrite").is_some_and(|v| !matches!(v, serde_json::Value::Bool(false) | serde_json::Value::Null)) {
                return Err("nothing is overwritten in a served folder".to_owned());
            }
            id.clone_into(shown);
            self.create(id, log).map_err(|why| format!("{why:#}"))?;
            return Ok(serde_json::json!({"path": id, "pages": 1}));
        }
        let entry = self.boards.get(id).ok_or("no board of that name is served")?;
        id.clone_into(shown);
        let path = std::path::absolute(&entry.path).map_err(|_| "the board cannot be found".to_owned())?;
        let mut args = call.args.clone();
        args["path"] = serde_json::json!(path.display().to_string());
        // the lines of the local agent are not the remote one's: a single line was made above
        match self.call_as(&call.tool, &args, self.now, true) {
            (AgentReply::Ok(value), _) => Ok(value),
            (AgentReply::Err(why), _) => Err(why),
            (AgentReply::OtherFile, _) => Err(NOT_ALLOWED.to_owned()),
        }
    }

    /// Answers a request to the registry. The lines for the log go to `log`.
    ///
    /// # Errors
    /// Why it cannot be done.
    pub fn handle(&mut self, request: Request, log: &mut Vec<String>) -> Result<Reply> {
        match request {
            Request::List => Ok(Reply::Boards(self.boards())),
            Request::Create(id) => self.create(&id, log).map(|()| Reply::Done),
            Request::NewLinks(id) => self.renew(&id, log).map(|()| Reply::Done),
            Request::Links(id) => self.links(&id).map(Reply::Links),
            Request::Import(id, board) => self.new_board(&id, &board.0, log).map(|()| Reply::Done),
            Request::Tool(call) => Ok(Reply::Tool(self.remote_call(&call, log))),
        }
    }

    fn links(&self, id: &str) -> Result<Vec<BoardLink>> {
        let board = self.boards.get(id).ok_or_else(|| anyhow!("no board of that name is served"))?;
        board_links(&board.state.keys, &self.options.address, &self.options.web_page)
    }

    fn create(&mut self, id: &str, log: &mut Vec<String>) -> Result<()> {
        check_id(id)?;
        self.new_board(id, &serial::to_json(&Document::new(id), false), log)
    }

    /// Writes the file of a board that does not exist yet and serves it. No file is ever replaced, and none is left behind when
    /// the board cannot be served.
    fn new_board(&mut self, id: &str, content: &str, log: &mut Vec<String>) -> Result<()> {
        check_id(id)?;
        let folded = fold_id(id);
        let taken = list(&self.folder.dir)?
            .entries
            .iter()
            .any(|(name, _)| name.to_str().and_then(|n| n.to_lowercase().strip_suffix(".inkboard").map(|stem| fold_id(stem) == folded)).unwrap_or(false));
        if taken || self.boards.keys().any(|other| fold_id(other) == folded) {
            bail!("there is already a board of that name");
        }
        if self.boards.len() >= self.options.max_boards {
            bail!("no more than {} boards are served", self.options.max_boards);
        }
        let path = board_path(&self.folder.dir, id);
        let serve = beside(&path, ".serve");
        plain_or_absent(&serve)?;
        // left by a board of that name that was removed: a new board does not give its former guests a way in
        if let Some(mut state) = BoardState::load(&serve, id)? {
            state.new_links()?;
            state.missing_since = None;
            state.save(&serve)?;
        }
        self.absent.remove(id);
        let mut file = OpenOptions::new().write(true).create_new(true).open(&path).with_context(|| format!("cannot create {}", path.display()))?;
        let written = file.write_all(content.as_bytes()).and_then(|()| file.sync_all());
        drop(file);
        written.with_context(|| format!("cannot write {}", path.display())).inspect_err(|_| {
            let _ = std::fs::remove_file(&path);
        })?;
        self.add(id, log).inspect_err(|_| {
            let _ = std::fs::remove_file(&path);
        })
    }

    fn renew(&mut self, id: &str, log: &mut Vec<String>) -> Result<()> {
        let board = self.boards.get_mut(id).ok_or_else(|| anyhow!("no board of that name is served"))?;
        if let Some(server) = &mut board.server {
            // guests already in keep their place, with the former keys; nobody new gets in with them
            server.host.regenerate_links()?;
            board.state.keys = server.host.keys().clone();
        } else {
            board.state.new_links()?;
        }
        (board.state_due, board.links_due) = (true, true);
        log.push(format!("[{id}] new link keys: the links given before no longer work"));
        self.write_due(log);
        if self.boards.get(id).is_some_and(|b| b.state_due) {
            bail!("the new keys could not be written yet: after a restart now, the former links would work again");
        }
        Ok(())
    }

    /// Says `line` about the file `name`, unless it was the last thing said about it.
    fn say_once(&mut self, name: OsString, line: String, log: &mut Vec<String>) {
        if self.said.get(&name) != Some(&line) {
            log.push(line.clone());
            self.said.insert(name, line);
        }
    }

    /// Looks at the folder: boards whose file is gone stop, new files are served.
    fn scan(&mut self, now: u64, log: &mut Vec<String>) {
        self.next_scan = now.saturating_add(SCAN_MS);
        let listing = match list(&self.folder.dir) {
            Ok(listing) => listing,
            // nothing is concluded from a folder that cannot be listed
            Err(e) => return self.say_once(OsString::new(), format!("ERROR: cannot list {}: {e}", self.folder.dir.display()), log),
        };
        self.said.remove(&OsString::new());
        if listing.complete {
            let there: HashSet<&str> = listing.entries.iter().filter_map(|(_, f)| if let Found::Board(id) = f { Some(id.as_str()) } else { None }).collect();
            let gone: Vec<String> = self.boards.keys().filter(|id| !there.contains(id.as_str())).cloned().collect();
            for id in gone {
                self.retire(&id, now, log);
            }
        }
        // before the newcomers: a board that is back is found as it should be
        self.watch_absences(now, log);
        let mut names = HashSet::new();
        for (name, found) in listing.entries {
            names.insert(name.clone());
            match found {
                // quoted as text, so that control and invisible characters show for what they are
                Found::Ignored(why) => self.say_once(name.clone(), format!("ignoring {:?}: {why}", name.to_string_lossy()), log),
                Found::Board(id) if self.boards.contains_key(&id) || self.asides.contains(&board_path(&self.folder.dir, &id)) => {
                    self.said.remove(&name);
                }
                Found::Board(id) => match self.add(&id, log) {
                    Ok(()) => {
                        self.said.remove(&name);
                    }
                    // tried again at each look: another server may let go of it, or the file be repaired
                    Err(why) => self.say_once(name, format!("[{id}] not served: {why:#}"), log),
                },
            }
        }
        self.said.retain(|name, _| name.is_empty() || names.contains(name) || name.to_string_lossy().ends_with(".serve"));
        self.write_due(log);
        let mut waiting = Vec::new();
        for kept in std::mem::take(&mut self.kept) {
            match keep(&self.folder.dir, &kept) {
                Ok(path) => log.push(format!("[{}] unsaved changes kept in {}", kept.id, path.display())),
                Err(_) => waiting.push(kept),
            }
        }
        self.kept = waiting;
    }

    /// Counts how long each board that has a state file has been missing, and ends the links of those gone for [`ABSENCE_MS`]. While
    /// the server runs the time is that of its loop, whatever is done to the time of day; the time of day only credits what passed
    /// before this run, and nothing when it was set back.
    fn watch_absences(&mut self, now: u64, log: &mut Vec<String>) {
        let Ok(listed) = state_ids(&self.folder.dir) else { return };
        // those being counted are looked at even when the listing leaves them out: only reading tells that a state is gone
        let ids: BTreeSet<String> = listed.into_iter().chain(self.absent.keys().cloned()).collect();
        for id in ids {
            let path = board_path(&self.folder.dir, &id);
            // the file system's own answer: where it ignores case, a board renamed by case alone is still there
            let there = match std::fs::symlink_metadata(&path) {
                Ok(found) => found.is_file(),
                Err(e) if e.kind() == ErrorKind::NotFound => false,
                Err(_) => continue,
            };
            let done = if there { self.back(&id, &path) } else { self.missing(&id, &path, now, log) };
            // a key no file name can take: what is said of the file itself in the listing is kept apart
            let name = OsString::from(format!("{id}/.serve"));
            match done {
                Ok(()) => {
                    self.said.remove(&name);
                }
                Err(why) => self.say_once(name, format!("[{id}] ERROR: {why:#} (will try again)"), log),
            }
        }
    }

    /// The board file is there: what was counted of an absence is forgotten.
    fn back(&mut self, id: &str, path: &Path) -> Result<()> {
        self.absent.remove(id);
        self.present.insert(fold_id(id));
        // a served board had its own forgotten when it was taken
        if self.boards.contains_key(id) {
            return Ok(());
        }
        let serve = beside(path, ".serve");
        plain_or_absent(&serve)?;
        if !matches!(BoardState::load(&serve, id), Ok(Some(BoardState { missing_since: Some(_), .. }))) {
            return Ok(());
        }
        plain_or_absent(&beside(path, ".lock"))?;
        let _lock = lock(path)?;
        if let Some(mut state) = BoardState::load(&serve, id)? {
            state.missing_since = None;
            state.save(&serve)?;
        }
        Ok(())
    }

    /// The board file is not there: the absence is recorded, and once long enough the state and links files are removed.
    fn missing(&mut self, id: &str, path: &Path, now: u64, log: &mut Vec<String>) -> Result<()> {
        let serve = beside(path, ".serve");
        plain_or_absent(&serve)?;
        // only a state of this board is ever removed: not that of a board served alone, nor a damaged or a copied one
        match BoardState::load(&serve, id) {
            Ok(Some(_)) => {}
            // gone, or made for another board: there is nothing left to count
            Ok(None) => {
                self.absent.remove(id);
                return Ok(());
            }
            Err(e) if e.downcast_ref::<OtherBoard>().is_some() => {
                self.absent.remove(id);
                return Ok(());
            }
            // unreadable for now (held by another program, half copied): what was counted stands
            Err(_) => return Ok(()),
        }
        plain_or_absent(&beside(path, ".lock"))?;
        let _lock = lock(path)?;
        let Some(mut state) = BoardState::load(&serve, id)? else { return Ok(()) };
        let time_of_day = self.options.wall.seconds();
        let recorded = state.missing_since.filter(|_| !self.present.contains(&fold_id(id)));
        let absence = self.absent.entry(id.to_owned()).or_insert_with(|| {
            let since = recorded.unwrap_or(time_of_day);
            let passed = time_of_day.saturating_sub(since).saturating_mul(1_000);
            Absence { since, ends: now.saturating_add(ABSENCE_MS.saturating_sub(passed).max(OWN_ABSENCE_MS)) }
        });
        if now < absence.ends {
            // written until it holds: a record left from an earlier absence is replaced
            if state.missing_since != Some(absence.since) {
                state.missing_since = Some(absence.since);
                state.save(&serve)?;
            }
            return Ok(());
        }
        // the state first: without it no former link opens anything
        std::fs::remove_file(&serve).with_context(|| format!("cannot remove {}", serve.display()))?;
        self.absent.remove(id);
        log.push(format!("[{id}] gone for {} minutes: its former links are ended", ABSENCE_MS / 60_000));
        let links = beside(path, ".links");
        if let Err(e) = std::fs::remove_file(&links)
            && e.kind() != ErrorKind::NotFound
        {
            // the state is gone: nothing looks at this board again before its file comes back
            log.push(format!("[{id}] ERROR: cannot remove {} (its links no longer work): {e}", links.display()));
        }
        Ok(())
    }

    /// Takes a board of the folder: its lock, its keys (made when it has none) and its links. The document is not read yet.
    fn add(&mut self, id: &str, log: &mut Vec<String>) -> Result<()> {
        let folded = fold_id(id);
        if let Some(other) = self.boards.keys().find(|other| fold_id(other) == folded) {
            bail!("its name differs from that of {other:?} only by case");
        }
        if self.boards.len() >= self.options.max_boards {
            bail!("no more than {} boards are served (--max-boards)", self.options.max_boards);
        }
        let path = board_path(&self.folder.dir, id);
        for suffix in [".serve", ".links", ".lock"] {
            plain_or_absent(&beside(&path, suffix))?;
        }
        let lock = lock(&path)?;
        let serve = beside(&path, ".serve");
        let (mut state, fresh) = match BoardState::load(&serve, id)? {
            Some(state) => (state, false),
            None => (BoardState::fresh(id)?, true),
        };
        // seen again: what was counted of an absence is forgotten
        self.present.insert(folded);
        let was_absent = state.missing_since.take().is_some();
        let keys = [&state.keys.edit, &state.keys.view];
        // a first frame must name one board only
        if let Some((other, _)) = self.boards.iter().find(|(_, b)| keys.iter().any(|k| **k == b.state.keys.edit || **k == b.state.keys.view)) {
            bail!("its link keys are those of {other:?} (a copied .serve file): delete its .serve file to make new links");
        }
        if fresh {
            state.save(&serve)?;
        }
        let entry = Entry {
            path,
            state,
            server: None,
            inbox: Inbox::default(),
            links_due: true,
            state_due: was_absent,
            trouble: None,
            unreadable: None,
            write_trouble: None,
            _lock: lock,
        };
        self.boards.insert(id.to_owned(), entry);
        log.push(format!("[{id}] served"));
        self.write_due(log);
        Ok(())
    }

    /// Writes the `.serve` and `.links` files that are still to be written.
    fn write_due(&mut self, log: &mut Vec<String>) {
        for (id, board) in &mut self.boards {
            if !board.state_due && !board.links_due {
                continue;
            }
            let written = (|| -> Result<()> {
                if board.state_due {
                    board.state.save(&beside(&board.path, ".serve"))?;
                    board.state_due = false;
                }
                if board.links_due {
                    let text = links_text(&board.state.keys, &self.options.address, &self.options.web_page, HOW_TO_END)?;
                    let path = beside(&board.path, ".links");
                    write_private(&path, text.as_bytes()).with_context(|| format!("cannot write {}", path.display()))?;
                    board.links_due = false;
                    log.push(format!("[{id}] links written to {}", path.display()));
                    self.written.push((id.clone(), path));
                }
                Ok(())
            })();
            // said once, and again only if the reason changes
            let trouble = written.err().map(|why| format!("[{id}] ERROR: {why:#} (will try again)"));
            if let Some(line) = &trouble
                && board.write_trouble.as_ref() != Some(line)
            {
                log.push(line.clone());
            }
            board.write_trouble = trouble;
        }
    }

    /// Reads the board and starts its session.
    fn load(&self, board: &mut Entry) -> Result<Server> {
        // the file may have changed since the last look at the folder
        if !std::fs::symlink_metadata(&board.path).is_ok_and(|found| found.is_file()) {
            bail!("the file is not there any more, or is not an ordinary file");
        }
        // taken before the read: a change made meanwhile is noticed
        let before = stamp(&board.path);
        let opened = open_board(&board.path, false).map_err(|e| {
            board.unreadable = before.filter(|_| content_is_wrong(&e));
            anyhow!(unreadable(&e))
        })?;
        board.unreadable = None;
        // counted and written before any number is given: a later load must start above them
        let mut state = board.state.clone();
        let first_participant = state.next_start()?;
        state.save(&beside(&board.path, ".serve"))?;
        (board.state, board.state_due) = (state, false);
        let options = Options {
            name: self.options.name.clone(),
            max_guests: self.options.max_guests,
            keys: board.state.keys.clone(),
            first_participant,
            entropy_seed: self.options.entropy_seed,
        };
        let mut server = Server::start(board.path.clone(), opened, options, Box::new(board.inbox.clone()))?;
        server.saver.never_recreate();
        server.wall = self.options.wall.clone();
        Ok(server)
    }

    /// Hands a connection to its board, loading it at the first one.
    fn deliver(&mut self, id: &str, mut connection: Box<dyn Connection>, log: &mut Vec<String>) {
        let Some(mut board) = self.boards.remove(id) else { return connection.close() };
        self.ensure_loaded(id, &mut board, log);
        if board.server.is_some() {
            board.inbox.push(connection);
        } else {
            // the guest sees a server it cannot reach: nothing else can be said to it
            connection.close();
        }
        self.boards.insert(id.to_owned(), board);
    }

    /// Reads the board if it is not in memory, at its first connection or its first call of the agent.
    fn ensure_loaded(&self, id: &str, board: &mut Entry, log: &mut Vec<String>) {
        if board.server.is_none() && !(board.unreadable.is_some() && board.unreadable == stamp(&board.path)) {
            match self.load(board) {
                Ok(server) => {
                    log.push(format!("[{id}] loaded"));
                    (board.server, board.trouble) = (Some(server), None);
                }
                Err(why) => {
                    let why = format!("{why:#}");
                    if board.trouble.as_ref() != Some(&why) {
                        log.push(format!("[{id}] ERROR: not served: {why}"));
                        board.trouble = Some(why);
                    }
                }
            }
        }
    }

    /// Stops a board whose file is gone. What was not written goes to `removed/`, never back into the folder.
    fn retire(&mut self, id: &str, now: u64, log: &mut Vec<String>) {
        let Some(board) = self.boards.remove(id) else { return };
        log.push(format!("[{id}] its file is gone: not served any more"));
        let Some(mut server) = board.server else { return };
        log.extend(server.receive(now).into_iter().map(|line| format!("[{id}] {line}")));
        if server.saver.unsaved(&server.ed) {
            let kept = Kept { id: id.to_owned(), doc: server.ed.doc.clone() };
            // written before the guests are told
            match keep(&self.folder.dir, &kept) {
                Ok(path) => log.push(format!("[{id}] unsaved changes kept in {}", path.display())),
                Err(why) => {
                    log.push(format!("[{id}] ERROR: its unsaved changes cannot be written: {why} (will try again)"));
                    self.kept.push(kept);
                }
            }
        }
        server.host.stop();
    }
}
