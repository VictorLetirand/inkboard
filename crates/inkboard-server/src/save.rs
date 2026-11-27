//! Writing the served board to disk: shortly after the changes stop, at the latest every few seconds while they go on, and never over
//! a file somebody else has changed meanwhile.

use inkboard_core::editor::Editor;
use inkboard_core::serial;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};

/// Quiet time after the last change before writing.
pub const QUIET_MS: u64 = 2_000;
/// Longest time a change waits while others keep coming.
pub const MAX_WAIT_MS: u64 = 10_000;

/// What a look at the saver did.
#[derive(Debug, PartialEq, Eq)]
pub enum Saved {
    /// Nothing to write, or not yet.
    Nothing,
    Written(PathBuf),
    /// The file had been changed by another program: the board now goes to this other file.
    Aside(PathBuf),
    /// Said once per series of failures; the next ones are silent until a write succeeds.
    Failed(String),
}

#[derive(Debug)]
pub struct Saver {
    path: PathBuf,
    /// Hash of the content we last read or wrote at `path`.
    on_disk: Option<u64>,
    saved_rev: u64,
    seen_rev: u64,
    first_change: Option<u64>,
    last_change: u64,
    failing: bool,
}

fn fingerprint(path: &Path) -> std::io::Result<Option<u64>> {
    match std::fs::read(path) {
        Ok(bytes) => {
            let mut h = DefaultHasher::new();
            bytes.hash(&mut h);
            Ok(Some(h.finish()))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

/// `plan.inkboard` → `plan.conflict-<seconds>.inkboard`.
fn aside(path: &Path) -> PathBuf {
    let seconds = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("board");
    let ext = path.extension().and_then(|s| s.to_str()).unwrap_or(serial::NATIVE_EXT);
    path.with_file_name(format!("{stem}.conflict-{seconds}.{ext}"))
}

impl Saver {
    /// `path` holds the board `ed` was just loaded from.
    ///
    /// # Errors
    /// When the file cannot be read.
    pub fn new(path: PathBuf, ed: &Editor) -> std::io::Result<Self> {
        let on_disk = fingerprint(&path)?;
        let rev = ed.revision();
        Ok(Self { path, on_disk, saved_rev: rev, seen_rev: rev, first_change: None, last_change: 0, failing: false })
    }

    /// The file the board is written to.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// To call often: writes when it is time.
    pub fn tick(&mut self, ed: &Editor, now: u64) -> Saved {
        let rev = ed.revision();
        if rev != self.seen_rev {
            self.seen_rev = rev;
            self.last_change = now;
            self.first_change.get_or_insert(now);
        }
        let Some(first) = self.first_change else { return Saved::Nothing };
        if now.saturating_sub(self.last_change) < QUIET_MS && now.saturating_sub(first) < MAX_WAIT_MS {
            return Saved::Nothing;
        }
        let saved = self.write(ed);
        if matches!(saved, Saved::Failed(_) | Saved::Nothing) && self.failing {
            // try again after a quiet period, not at every look
            (self.first_change, self.last_change) = (Some(now), now);
        }
        saved
    }

    /// Writes now if anything changed since the last write.
    ///
    /// # Errors
    /// The reason the board could not be written.
    pub fn flush(&mut self, ed: &Editor) -> Result<Saved, String> {
        if ed.revision() == self.saved_rev {
            return Ok(Saved::Nothing);
        }
        self.failing = false;
        match self.write(ed) {
            Saved::Failed(why) => Err(why),
            done => Ok(done),
        }
    }

    fn write(&mut self, ed: &Editor) -> Saved {
        let result = self.try_write(ed);
        match result {
            Ok(done) => {
                self.failing = false;
                self.first_change = None;
                self.saved_rev = ed.revision();
                self.seen_rev = self.saved_rev;
                done
            }
            Err(_) if self.failing => Saved::Nothing,
            Err(why) => {
                self.failing = true;
                Saved::Failed(why)
            }
        }
    }

    fn try_write(&mut self, ed: &Editor) -> Result<Saved, String> {
        let current = fingerprint(&self.path).map_err(|e| format!("cannot read {}: {e}", self.path.display()))?;
        // a file that was removed is simply written again
        let foreign = current.is_some() && current != self.on_disk;
        let target = if foreign { aside(&self.path) } else { self.path.clone() };
        serial::save(&ed.doc, &target).map_err(|e| format!("cannot write {}: {e}", target.display()))?;
        self.on_disk = fingerprint(&target).map_err(|e| format!("cannot read {}: {e}", target.display()))?;
        self.path.clone_from(&target);
        Ok(if foreign { Saved::Aside(target) } else { Saved::Written(target) })
    }
}
