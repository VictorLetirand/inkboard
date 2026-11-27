//! What a served board keeps beside its file: the secrets that make its links, the relay they name, and the lock that lets one server
//! only serve it. A served folder has one network identity for all its boards ([`ServerState`]), and each board keeps only its own
//! link keys ([`BoardState`]).

use crate::folder::fold_id;
use anyhow::{Context, Result, bail};
use inkboard_host::HostKeys;
use inkboard_session::crypto::{Entropy, KEY_LEN, OsEntropy, SessionKey};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::fmt::Write as _;
use std::fs::{File, OpenOptions};
use std::io::Write as _;
use std::path::{Path, PathBuf};

/// `<board>.serve` of a board served alone (`serve <file>`).
const VERSION: u32 = 1;
/// `<board>.serve` of a board of a served folder: no identity and no relay of its own.
const BOARD_VERSION: u32 = 2;
/// The identity file of a served folder.
const SERVER_VERSION: u32 = 1;
/// Participant numbers left to each start: a server never gives a number it gave before (see `HostConfig::first_participant`).
pub const NUMBERS_PER_START: u32 = 100_000;
const TOO_MANY_STARTS: &str = "this board was started too many times: remove its .serve file to begin again with new links";

/// `<file><suffix>`, beside the file.
#[must_use]
pub fn beside(file: &Path, suffix: &str) -> PathBuf {
    let mut name = file.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

/// The content of `<board>.serve`.
#[derive(Clone, PartialEq, Eq)]
pub struct State {
    /// Secret of the network identity written in the links.
    pub identity: [u8; 32],
    /// Keys of the edit and read-only links.
    pub keys: HostKeys,
    /// The relay the links name, once one was reached.
    pub relay: Option<String>,
    /// Number of starts so far.
    pub starts: u32,
}

/// Never shows a secret.
impl std::fmt::Debug for State {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("State").field("relay", &self.relay).field("starts", &self.starts).finish_non_exhaustive()
    }
}

/// The state file names another board: what [`BoardState::load`] says of a copied or renamed one, told apart from a file that
/// merely cannot be read for now.
#[derive(Debug)]
pub struct OtherBoard;

impl std::fmt::Display for OtherBoard {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // the name it records is not quoted: what a file says does not go to the log
        f.write_str("it was made for a board of another name (copied or renamed): delete it to make new links for this one")
    }
}

impl std::error::Error for OtherBoard {}

/// The content of `<board>.serve` for a board of a served folder (version 2).
#[derive(Clone, PartialEq, Eq)]
pub struct BoardState {
    /// The identifier of the board the file was made for, folded ([`fold_id`]): a copy taken to another board is refused.
    pub board: String,
    /// Keys of the edit and read-only links.
    pub keys: HostKeys,
    /// Number of times the board was loaded so far.
    pub starts: u32,
    /// Since when the board file has been seen to be missing (seconds since 1970), while it is.
    pub missing_since: Option<u64>,
}

/// Never shows a secret.
impl std::fmt::Debug for BoardState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BoardState").field("starts", &self.starts).finish_non_exhaustive()
    }
}

/// What a served folder keeps for all its boards: the network identity written in every link, and the relay they name.
#[derive(Clone, PartialEq, Eq)]
pub struct ServerState {
    /// Secret of the network identity written in the links.
    pub identity: [u8; 32],
    /// The relay the links name, once one was reached.
    pub relay: Option<String>,
    /// Number of starts so far.
    pub starts: u32,
}

/// Never shows a secret.
impl std::fmt::Debug for ServerState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ServerState").field("relay", &self.relay).field("starts", &self.starts).finish_non_exhaustive()
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Stored {
    version: u32,
    identity: String,
    edit: String,
    view: String,
    relay: Option<String>,
    starts: u32,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredBoard {
    version: u32,
    board: String,
    edit: String,
    view: String,
    starts: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    missing_since: Option<u64>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredServer {
    version: u32,
    identity: String,
    relay: Option<String>,
    starts: u32,
}

fn to_hex(bytes: &[u8]) -> String {
    let mut text = String::with_capacity(2 * bytes.len());
    for b in bytes {
        // writing to a string cannot fail
        let _ = write!(text, "{b:02x}");
    }
    text
}

fn from_hex(text: &str) -> Result<[u8; KEY_LEN]> {
    if text.len() != 2 * KEY_LEN || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        bail!("a key is not {} hexadecimal digits", 2 * KEY_LEN);
    }
    let mut out = [0u8; KEY_LEN];
    for (i, b) in out.iter_mut().enumerate() {
        *b = u8::from_str_radix(&text[2 * i..2 * i + 2], 16)?;
    }
    Ok(out)
}

fn secret(entropy: &mut dyn Entropy) -> Result<[u8; 32]> {
    let mut b = [0u8; 32];
    entropy.fill(&mut b)?;
    Ok(b)
}

/// 256 bits from the system, as 64 hexadecimal digits.
pub(crate) fn new_token() -> Result<String> {
    Ok(to_hex(&secret(&mut OsEntropy)?))
}

fn link_keys(edit: &str, view: &str) -> Result<HostKeys> {
    Ok(HostKeys { edit: SessionKey::from_bytes(from_hex(edit)?), view: SessionKey::from_bytes(from_hex(view)?) })
}

fn parse_json<T: DeserializeOwned>(text: &str) -> Result<T> {
    // the error of the parser may quote the file: it is not passed on
    serde_json::from_str(text).map_err(|e| anyhow::anyhow!("not a state file (line {})", e.line()))
}

/// The version a state file claims, read before anything else is expected of it.
fn version_of(text: &str) -> Result<u32> {
    #[derive(Deserialize)]
    struct Version {
        version: u32,
    }
    Ok(parse_json::<Version>(text)?.version)
}

/// The text of `path`, `None` when there is no such file.
fn read_if_there(path: &Path) -> Result<Option<String>> {
    match std::fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e).with_context(|| format!("cannot read {}", path.display())),
    }
}

/// The number of the first guest of one more start, and the new count of starts.
fn one_more_start(starts: u32) -> Result<(u32, u32)> {
    let first = starts.checked_mul(NUMBERS_PER_START).and_then(|n| n.checked_add(1));
    first.zip(starts.checked_add(1)).context(TOO_MANY_STARTS)
}

fn save_private<T: Serialize>(stored: &T, path: &Path) -> Result<()> {
    write_private(path, serde_json::to_string_pretty(stored)?.as_bytes()).with_context(|| format!("cannot write {}", path.display()))
}

impl State {
    /// A state with a new identity and new keys.
    ///
    /// # Errors
    /// When the system gives no randomness.
    pub fn fresh() -> Result<Self> {
        let mut entropy = OsEntropy;
        Ok(Self { identity: secret(&mut entropy)?, keys: HostKeys::generate(&mut entropy)?, relay: None, starts: 0 })
    }

    /// Reads `path`; a missing file gives a fresh state. A file that cannot be understood is an error: replacing it would silently
    /// end every link already given.
    ///
    /// # Errors
    /// When the file exists and cannot be read or understood.
    pub fn load_or_fresh(path: &Path) -> Result<Self> {
        let Some(text) = read_if_there(path)? else { return Self::fresh() };
        Self::parse(&text)
            .with_context(|| format!("{} cannot be understood; it was left as it is (move it away to start with a new identity and new links)", path.display()))
    }

    fn parse(text: &str) -> Result<Self> {
        match version_of(text)? {
            VERSION => {}
            BOARD_VERSION => bail!("it belongs to a board of a served folder: serve the folder"),
            other => bail!("state file version {other} is not supported"),
        }
        let s: Stored = parse_json(text)?;
        Ok(Self { identity: from_hex(&s.identity)?, keys: link_keys(&s.edit, &s.view)?, relay: s.relay, starts: s.starts })
    }

    /// New link keys: the links given so far stop working. The identity stays.
    ///
    /// # Errors
    /// When the system gives no randomness.
    pub fn new_links(&mut self) -> Result<()> {
        self.keys = HostKeys::generate(&mut OsEntropy)?;
        Ok(())
    }

    /// Counts one more start and returns the number of its first guest.
    ///
    /// # Errors
    /// When every number has been used.
    pub fn next_start(&mut self) -> Result<u32> {
        let (first, starts) = one_more_start(self.starts)?;
        self.starts = starts;
        Ok(first)
    }

    /// Writes the state, readable by its owner only where the system has such rights.
    ///
    /// # Errors
    /// The I/O error; the previous file is then left as it was.
    pub fn save(&self, path: &Path) -> Result<()> {
        let stored = Stored {
            version: VERSION,
            identity: to_hex(&self.identity),
            edit: to_hex(self.keys.edit.as_bytes()),
            view: to_hex(self.keys.view.as_bytes()),
            relay: self.relay.clone(),
            starts: self.starts,
        };
        save_private(&stored, path)
    }
}

impl BoardState {
    /// A state with new keys for the board `id`.
    ///
    /// # Errors
    /// When the system gives no randomness.
    pub fn fresh(id: &str) -> Result<Self> {
        Ok(Self { board: fold_id(id), keys: HostKeys::generate(&mut OsEntropy)?, starts: 0, missing_since: None })
    }

    /// Reads `path`, the state file of the board `id`; `None` when there is no such file. A file that cannot be understood, that
    /// `serve <file>` wrote, or that was made for another board (copied or renamed) is an error: replacing it would silently end
    /// links already given, and using it would let the links of one board open another.
    ///
    /// # Errors
    /// When the file exists and cannot be used.
    pub fn load(path: &Path, id: &str) -> Result<Option<Self>> {
        let Some(text) = read_if_there(path)? else { return Ok(None) };
        let state = Self::parse(&text).and_then(|state| {
            if state.board != fold_id(id) {
                return Err(OtherBoard.into());
            }
            Ok(state)
        });
        state.with_context(|| format!("{} was left as it is", path.display())).map(Some)
    }

    fn parse(text: &str) -> Result<Self> {
        match version_of(text)? {
            BOARD_VERSION => {}
            VERSION => bail!("it comes from `serve <file>`, whose links a served folder does not take over: delete it to make new links"),
            other => bail!("state file version {other} is not supported"),
        }
        let s: StoredBoard = parse_json(text)?;
        let keys = link_keys(&s.edit, &s.view)?;
        // the key that opens a first frame gives the role: the same key twice would let a read-only link edit
        if keys.edit == keys.view {
            bail!("its two keys are the same");
        }
        Ok(Self { board: s.board, keys, starts: s.starts, missing_since: s.missing_since })
    }

    /// New link keys: the links given so far stop working.
    ///
    /// # Errors
    /// When the system gives no randomness.
    pub fn new_links(&mut self) -> Result<()> {
        self.keys = HostKeys::generate(&mut OsEntropy)?;
        Ok(())
    }

    /// Counts one more load of the board and returns the number of its first guest.
    ///
    /// # Errors
    /// When every number has been used.
    pub fn next_start(&mut self) -> Result<u32> {
        let (first, starts) = one_more_start(self.starts)?;
        self.starts = starts;
        Ok(first)
    }

    /// Writes the state, as [`State::save`].
    ///
    /// # Errors
    /// The I/O error; the previous file is then left as it was.
    pub fn save(&self, path: &Path) -> Result<()> {
        let stored = StoredBoard {
            version: BOARD_VERSION,
            board: self.board.clone(),
            edit: to_hex(self.keys.edit.as_bytes()),
            view: to_hex(self.keys.view.as_bytes()),
            starts: self.starts,
            missing_since: self.missing_since,
        };
        save_private(&stored, path)
    }
}

impl ServerState {
    /// Reads `path`; a missing file gives a new identity. A file that cannot be understood is an error: nothing is made again.
    ///
    /// # Errors
    /// When the file exists and cannot be read or understood, or the system gives no randomness.
    pub fn load_or_fresh(path: &Path) -> Result<Self> {
        let Some(text) = read_if_there(path)? else { return Ok(Self { identity: secret(&mut OsEntropy)?, relay: None, starts: 0 }) };
        Self::parse(&text)
            .with_context(|| format!("{} cannot be understood; it was left as it is (move it away to start with a new identity and new links)", path.display()))
    }

    fn parse(text: &str) -> Result<Self> {
        let version = version_of(text)?;
        if version != SERVER_VERSION {
            bail!("server file version {version} is not supported");
        }
        let s: StoredServer = parse_json(text)?;
        Ok(Self { identity: from_hex(&s.identity)?, relay: s.relay, starts: s.starts })
    }

    /// Writes the state, as [`State::save`].
    ///
    /// # Errors
    /// The I/O error; the previous file is then left as it was.
    pub fn save(&self, path: &Path) -> Result<()> {
        save_private(&StoredServer { version: SERVER_VERSION, identity: to_hex(&self.identity), relay: self.relay.clone(), starts: self.starts }, path)
    }
}

/// Replaces `path` atomically with a file only its owner can read (Unix; elsewhere the rights of the folder apply).
///
/// # Errors
/// The I/O error of the creation, write or rename.
pub fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let tmp = beside(path, ".tmp");
    let _ = std::fs::remove_file(&tmp);
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut f = options.open(&tmp)?;
    f.write_all(bytes)?;
    f.sync_all()?;
    drop(f);
    std::fs::rename(&tmp, path)
}

/// Takes the lock of a board; it is held as long as the returned file lives.
///
/// # Errors
/// When another server holds it, or the lock file cannot be made.
pub fn lock(board: &Path) -> Result<File> {
    lock_file(&beside(board, ".lock"), board)
}

/// Locks `path` for the one server of `served`.
pub(crate) fn lock_file(path: &Path, served: &Path) -> Result<File> {
    let file = OpenOptions::new().create(true).truncate(false).write(true).open(path).with_context(|| format!("cannot open {}", path.display()))?;
    match file.try_lock() {
        Ok(()) => Ok(file),
        Err(std::fs::TryLockError::WouldBlock) => bail!("another server is already serving {}", served.display()),
        Err(std::fs::TryLockError::Error(e)) => Err(e).with_context(|| format!("cannot lock {}", path.display())),
    }
}
