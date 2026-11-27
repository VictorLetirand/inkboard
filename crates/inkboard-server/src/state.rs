//! What a served board keeps beside its file: the secrets that make its links, the relay they name, and the lock that lets one server
//! only serve it.

use anyhow::{Context, Result, bail};
use inkboard_host::HostKeys;
use inkboard_session::crypto::{Entropy, KEY_LEN, OsEntropy, SessionKey};
use serde::{Deserialize, Serialize};
use std::fmt::Write as _;
use std::fs::{File, OpenOptions};
use std::io::Write as _;
use std::path::{Path, PathBuf};

const VERSION: u32 = 1;
/// Participant numbers left to each start: a server never gives a number it gave before (see `HostConfig::first_participant`).
pub const NUMBERS_PER_START: u32 = 100_000;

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
        let text = match std::fs::read_to_string(path) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Self::fresh(),
            Err(e) => return Err(e).with_context(|| format!("cannot read {}", path.display())),
        };
        Self::parse(&text)
            .with_context(|| format!("{} cannot be understood; it was left as it is (move it away to start with a new identity and new links)", path.display()))
    }

    fn parse(text: &str) -> Result<Self> {
        // the error of the parser may quote the file: it is not passed on
        let s: Stored = serde_json::from_str(text).map_err(|e| anyhow::anyhow!("not a state file (line {})", e.line()))?;
        if s.version != VERSION {
            bail!("state file version {} is not supported", s.version);
        }
        let keys = HostKeys { edit: SessionKey::from_bytes(from_hex(&s.edit)?), view: SessionKey::from_bytes(from_hex(&s.view)?) };
        Ok(Self { identity: from_hex(&s.identity)?, keys, relay: s.relay, starts: s.starts })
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
        let first = self.starts.checked_mul(NUMBERS_PER_START).and_then(|n| n.checked_add(1));
        let (Some(first), Some(starts)) = (first, self.starts.checked_add(1)) else {
            bail!("this board was started too many times: remove its .serve file to begin again with new links");
        };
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
        write_private(path, serde_json::to_string_pretty(&stored)?.as_bytes()).with_context(|| format!("cannot write {}", path.display()))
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
    let path = beside(board, ".lock");
    let file = OpenOptions::new().create(true).truncate(false).write(true).open(&path).with_context(|| format!("cannot open {}", path.display()))?;
    match file.try_lock() {
        Ok(()) => Ok(file),
        Err(std::fs::TryLockError::WouldBlock) => bail!("another server is already serving {}", board.display()),
        Err(std::fs::TryLockError::Error(e)) => Err(e).with_context(|| format!("cannot lock {}", path.display())),
    }
}
