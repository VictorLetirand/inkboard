//! Writing the served board to disk: shortly after the changes stop, at the latest every few seconds while they go on, and never over
//! a file somebody else has changed meanwhile.

use inkboard_core::editor::Editor;
use inkboard_core::model::Document;
use inkboard_core::serial;
use std::fs::OpenOptions;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::Write;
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
    /// The board file is gone and must not be brought back: nothing was written (only after [`Saver::never_recreate`]).
    Gone,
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
    /// The file that must still be there for anything to be written (see [`Saver::never_recreate`]).
    required: Option<PathBuf>,
}

/// What tells two contents of a board file apart.
#[must_use]
pub fn hash(bytes: &[u8]) -> u64 {
    let mut h = DefaultHasher::new();
    bytes.hash(&mut h);
    h.finish()
}

fn fingerprint(path: &Path) -> std::io::Result<Option<u64>> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(Some(hash(&bytes))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

/// Writes `doc` to `path` atomically and returns the hash of what was written. Images that nothing shows any more are left out of the
/// file, as the application does, so that it does not grow for ever. The temporary file has a name of its own and is never one that
/// already exists: another program saving the same board, or a link planted there, is not touched.
///
/// # Errors
/// The I/O error; the file at `path` is then left as it was.
pub fn write_board(doc: &Document, path: &Path) -> std::io::Result<u64> {
    write(doc, path, || true).map(|(written, _)| written)
}

/// [`write_board`], asking `wanted` once the new content is ready on disk, just before it replaces `path`: `None` when the answer is
/// no, and nothing is then changed.
///
/// # Errors
/// As [`write_board`].
pub fn write_board_if(doc: &Document, path: &Path, wanted: impl FnOnce() -> bool) -> std::io::Result<Option<u64>> {
    write(doc, path, wanted).map(|(written, replaced)| replaced.then_some(written))
}

/// The hash of the new content, and whether it replaced the file.
fn write(doc: &Document, path: &Path, wanted: impl FnOnce() -> bool) -> std::io::Result<(u64, bool)> {
    // the copy shares the images' bytes; the document kept in memory still has them all, so that an undo can bring one back
    let mut pruned = doc.clone();
    pruned.prune_assets();
    let bytes = serial::to_json(&pruned, false).into_bytes();
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let mut name = path.as_os_str().to_owned();
    name.push(format!(".{}-{nanos}.tmp", std::process::id()));
    let tmp = PathBuf::from(name);
    let mut file = OpenOptions::new().write(true).create_new(true).open(&tmp)?;
    let written = file.write_all(&bytes).and_then(|()| file.sync_all());
    drop(file);
    let replaced = written.and_then(|()| if wanted() { std::fs::rename(&tmp, path).map(|()| true) } else { Ok(false) });
    if !matches!(replaced, Ok(true)) {
        let _ = std::fs::remove_file(&tmp);
    }
    Ok((hash(&bytes), replaced?))
}

/// `plan.inkboard` → `plan.conflict-<seconds>.inkboard`.
fn aside(path: &Path) -> PathBuf {
    let seconds = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("board");
    let ext = path.extension().and_then(|s| s.to_str()).unwrap_or(serial::NATIVE_EXT);
    path.with_file_name(format!("{stem}.conflict-{seconds}.{ext}"))
}

impl Saver {
    /// `ed` holds the board read from `path`, whose content then had the hash `on_disk`.
    #[must_use]
    pub fn new(path: PathBuf, on_disk: u64, ed: &Editor) -> Self {
        let rev = ed.revision();
        Self { path, on_disk: Some(on_disk), saved_rev: rev, seen_rev: rev, first_change: None, last_change: 0, failing: false, required: None }
    }

    /// From now on, once the board file the saver was made for is gone (or is not an ordinary file any more), nothing is written,
    /// neither there nor beside: writing would bring back a board somebody removed.
    pub fn never_recreate(&mut self) {
        self.required = Some(self.path.clone());
    }

    /// Whether `ed` holds changes that were not written.
    #[must_use]
    pub fn unsaved(&self, ed: &Editor) -> bool {
        ed.revision() != self.saved_rev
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
            // nothing was written: the changes stay unsaved
            Ok(Saved::Gone) => Saved::Gone,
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
        if let Some(file) = &self.required {
            match std::fs::symlink_metadata(file) {
                Ok(found) if found.is_file() => {}
                Ok(_) => return Ok(Saved::Gone),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Saved::Gone),
                Err(e) => return Err(format!("cannot read {}: {e}", file.display())),
            }
        }
        let current = fingerprint(&self.path).map_err(|e| format!("cannot read {}: {e}", self.path.display()))?;
        // a file that was removed is simply written again
        let foreign = current.is_some() && current != self.on_disk;
        let target = if foreign { aside(&self.path) } else { self.path.clone() };
        // asked again once the content is ready: writing a large board leaves time for somebody to remove the file
        let still_there = || {
            self.required.as_ref().is_none_or(|file| match std::fs::symlink_metadata(file) {
                Ok(found) => found.is_file(),
                Err(e) => e.kind() != std::io::ErrorKind::NotFound,
            })
        };
        let written = write_board_if(&ed.doc, &target, still_there).map_err(|e| format!("cannot write {}: {e}", target.display()))?;
        let Some(written) = written else { return Ok(Saved::Gone) };
        self.on_disk = Some(written);
        self.path.clone_from(&target);
        Ok(if foreign { Saved::Aside(target) } else { Saved::Written(target) })
    }
}
