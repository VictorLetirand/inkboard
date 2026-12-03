//! Where boards and their companion files live.
//!
//! Everything is an object with a name (`Plan.inkboard`, `Plan.inkboard.serve`, `servers/ab12`), some bytes and a version. The
//! [`Storage`] trait is what a server needs from its storage; [`LocalFolder`] is a folder (the behaviour of today's server),
//! [`Memory`] is for tests (with failures that can be injected). An S3-compatible bucket will be a third implementation.
//! The design is in `docs/STORAGE_BACKENDS.md`.

pub mod conformance;
mod lease;
mod local;
mod memory;
mod mirror;
#[cfg(feature = "s3")]
mod s3;

pub use lease::{Held, Lease};
pub use local::LocalFolder;
pub use memory::Memory;
pub use mirror::{Mirror, Report};
#[cfg(feature = "s3")]
pub use s3::{S3, Settings as S3Settings};
use std::fmt;

/// Longest name accepted, in bytes.
pub const MAX_NAME_LEN: usize = 512;

/// What tells that an object changed: opaque, only to be compared for equality.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Version(pub String);

/// An object seen in a listing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub size: u64,
    pub version: Version,
}

/// An object read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stored {
    pub bytes: Vec<u8>,
    pub version: Version,
}

/// What a write requires of what is already there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Condition {
    /// Nothing: the object is replaced, or made.
    Any,
    /// The object must not exist.
    IfAbsent,
    /// The object must exist and be at this version.
    IfVersion(Version),
}

/// Why a call failed. `Unavailable` is the only one worth trying again.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StorageError {
    NotFound(String),
    /// The condition of a write was not met: someone else changed the object (or made it).
    Conflict(String),
    /// The storage cannot be reached or is out of room for now.
    Unavailable(String),
    Denied(String),
    /// What is stored is not what it should be.
    Corrupt(String),
    InvalidName(String),
}

impl fmt::Display for StorageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (what, name) = match self {
            Self::NotFound(n) => ("not found", n),
            Self::Conflict(n) => ("changed by someone else", n),
            Self::Unavailable(n) => ("storage unavailable", n),
            Self::Denied(n) => ("not allowed", n),
            Self::Corrupt(n) => ("corrupt", n),
            Self::InvalidName(n) => ("invalid name", n),
        };
        write!(f, "{what}: {name}")
    }
}

impl std::error::Error for StorageError {}

/// Names are `/`-separated segments. They are checked the same way by every storage, so that a name valid here is valid there.
///
/// # Errors
/// When the name is empty, longer than [`MAX_NAME_LEN`], has an empty segment, `.` or `..`, a control character, one of
/// `\ : * ? " < > |`, or a segment ending with a space or a dot.
pub fn check_name(name: &str) -> Result<(), StorageError> {
    let bad = |why: &str| Err(StorageError::InvalidName(format!("{name:?} ({why})")));
    if name.is_empty() || name.len() > MAX_NAME_LEN {
        return bad("empty or too long");
    }
    for part in name.split('/') {
        if part.is_empty() || part == "." || part == ".." {
            return bad("empty, `.` or `..` segment");
        }
        if part.ends_with(' ') || part.ends_with('.') {
            return bad("a segment ends with a space or a dot");
        }
        if part.chars().any(|c| c.is_control() || "\\:*?\"<>|".contains(c)) {
            return bad("forbidden character");
        }
    }
    Ok(())
}

/// What a server needs from where it keeps its objects. A write is all or nothing: a crash leaves the old object or the new one.
pub trait Storage: Send + Sync + fmt::Debug {
    /// The objects whose name starts with `prefix` (`""` for all of them), by name.
    ///
    /// # Errors
    /// [`StorageError::Unavailable`] or [`StorageError::Denied`] when the storage cannot be listed.
    fn list(&self, prefix: &str) -> Result<Vec<Entry>, StorageError>;

    /// # Errors
    /// [`StorageError::NotFound`] when there is no such object.
    fn get(&self, name: &str) -> Result<Stored, StorageError>;

    /// Writes an object and returns its new version.
    ///
    /// # Errors
    /// [`StorageError::Conflict`] when `cond` is not met (nothing is written).
    fn put(&self, name: &str, bytes: &[u8], cond: &Condition) -> Result<Version, StorageError>;

    /// With `Some(version)` the object is removed only if it is still at this version.
    ///
    /// # Errors
    /// [`StorageError::NotFound`] when there is no such object, [`StorageError::Conflict`] when its version is another one.
    fn delete(&self, name: &str, if_version: Option<&Version>) -> Result<(), StorageError>;

    /// Makes `to` a copy of `from` (replacing it) and returns its version. `from` stays.
    ///
    /// # Errors
    /// [`StorageError::NotFound`] when `from` does not exist.
    fn copy(&self, from: &str, to: &str) -> Result<Version, StorageError> {
        let got = self.get(from)?;
        self.put(to, &got.bytes, &Condition::Any)
    }
}

impl<T: Storage + ?Sized> Storage for std::sync::Arc<T> {
    fn list(&self, prefix: &str) -> Result<Vec<Entry>, StorageError> {
        (**self).list(prefix)
    }
    fn get(&self, name: &str) -> Result<Stored, StorageError> {
        (**self).get(name)
    }
    fn put(&self, name: &str, bytes: &[u8], cond: &Condition) -> Result<Version, StorageError> {
        (**self).put(name, bytes, cond)
    }
    fn delete(&self, name: &str, if_version: Option<&Version>) -> Result<(), StorageError> {
        (**self).delete(name, if_version)
    }
    fn copy(&self, from: &str, to: &str) -> Result<Version, StorageError> {
        (**self).copy(from, to)
    }
}
