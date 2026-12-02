//! File mode beside `inkboard-server`: a board somebody serves is written by that server only, and the server's own files are neither
//! read nor written. Whoever can write on a served board can ask the agent for either.

use super::Res;
use std::fs::{OpenOptions, TryLockError};
use std::io::Write as _;
use std::path::{Component, Path, PathBuf};

const SERVED: &str = "this board is served by inkboard-server (or is in a folder it serves), which alone writes it: run inkboard-mcp with --live-file \
    <the discovery file the server says at its start> (if it already is, the server did not answer: try again)";
const RESERVED: &str = "this name is reserved for the files of inkboard-server (keys, links, locks, discovery, restore points): no tool reads or writes it";
/// The lock a server holds on a folder it serves, and the folder of what it keeps there.
const FOLDER_LOCK: &str = ".inkboard-server.lock";
const KEPT: &str = ".inkboard-server";

/// Whether the name is one of a server's files, as written.
fn reserved_name(path: &Path) -> bool {
    let mut parts = path
        .components()
        .filter_map(|c| match c {
            Component::Normal(part) => Some(part.to_string_lossy().to_lowercase()),
            _ => None,
        })
        .peekable();
    while let Some(part) = parts.next() {
        // Windows drops dots and spaces at the end of a name
        let name = part.trim_end_matches(['.', ' ']);
        if parts.peek().is_some() {
            if name == KEPT {
                return true;
            }
            continue;
        }
        // and reads `name:stream` as a part of the file `name`
        if cfg!(windows) && part.contains(':') {
            return true;
        }
        let name = name.strip_suffix(".tmp").unwrap_or(name);
        return name.starts_with(KEPT) || [".serve", ".links", ".lock", ".live.json"].iter().any(|end| name.ends_with(end));
    }
    false
}

/// The file `path` leads to, links followed, as far as it exists.
fn real(path: &Path) -> Option<PathBuf> {
    path.canonicalize().ok().or_else(|| Some(path.parent()?.canonicalize().ok()?.join(path.file_name()?)))
}

/// Refuses the files of a server, under their name or through a link.
pub(super) fn refuse_reserved(path: &Path) -> Res<()> {
    if reserved_name(path) || real(path).is_some_and(|p| reserved_name(&p)) { Err(RESERVED.into()) } else { Ok(()) }
}

/// Whether somebody holds the lock `file`. A lock that cannot be looked at counts as held.
fn locked(file: &Path) -> bool {
    match OpenOptions::new().read(true).open(file) {
        Ok(f) => match f.try_lock_shared() {
            // dropping the file gives the lock back
            Ok(()) => false,
            Err(TryLockError::WouldBlock | TryLockError::Error(_)) => true,
        },
        Err(e) => e.kind() != std::io::ErrorKind::NotFound,
    }
}

fn beside(file: &Path, suffix: &str) -> PathBuf {
    let mut name = file.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

/// `plan.conflict-<seconds>.inkboard`, where a server saves once `plan.inkboard` was changed behind its back, is held by the lock of
/// that board: the name it came from.
fn conflict_of(path: &Path) -> Option<PathBuf> {
    let (board, seconds) = path.file_stem()?.to_str()?.rsplit_once(".conflict-")?;
    let extension = path.extension()?.to_str()?;
    (!seconds.is_empty() && seconds.bytes().all(|b| b.is_ascii_digit())).then(|| path.with_file_name(format!("{board}.{extension}")))
}

fn board_locked(path: &Path) -> bool {
    let held = |p: &Path| locked(&beside(p, ".lock"));
    [Some(path.to_owned()), real(path)].into_iter().flatten().any(|p| held(&p) || conflict_of(&p).is_some_and(|board| held(&board)))
}

fn folder_served(path: &Path) -> bool {
    [Some(path.to_owned()), real(path)].into_iter().flatten().any(|p| p.parent().is_some_and(|dir| locked(&dir.join(FOLDER_LOCK))))
}

/// Said when a file would be made from a served board, or put on it.
pub(super) const FILES_REFUSED: &str = "Refused: on a server, anyone who holds a link can write on the board: no file is made from it and none is put \n    on it, whether through the file or with --live-file. render without \"output\" shows it.";

/// Whether a server holds the board of `path`, or the folder it is in.
pub(super) fn is_served(path: &Path) -> bool {
    board_locked(path) || folder_served(path)
}

/// # Errors
/// When the file may not be written: a server holds it or its folder.
pub(super) fn refuse_served(path: &Path) -> Res<()> {
    if is_served(path) { Err(SERVED.into()) } else { Ok(()) }
}

/// `create_board` where a server may be: `Ok(false)` when none is, and the usual rules apply. In a served folder only a new
/// `.inkboard` file is made, here, and never over another.
///
/// # Errors
/// When the board may not be made.
pub(super) fn create_beside_server(path: &Path, overwrite: bool, content: impl FnOnce() -> String) -> Res<bool> {
    if board_locked(path) {
        return Err(SERVED.into());
    }
    if !folder_served(path) {
        return Ok(false);
    }
    if overwrite {
        return Err(format!("nothing is overwritten in a served folder: {SERVED}"));
    }
    if path.extension().is_none_or(|e| e != "inkboard") {
        return Err("a board made in a served folder is named <name>.inkboard".into());
    }
    // left by a board of that name that was removed: its links would open the new one until the server ends them
    if [".serve", ".links"].iter().any(|suffix| std::fs::symlink_metadata(beside(path, suffix)).is_ok()) {
        return Err("a board of that name was removed from the served folder and its links are not ended yet: choose another name".into());
    }
    let mut file = OpenOptions::new().write(true).create_new(true).open(path).map_err(|e| {
        if e.kind() == std::io::ErrorKind::AlreadyExists {
            format!("{} already exists: nothing is overwritten in a served folder", path.display())
        } else {
            format!("writing {}: {e}", path.display())
        }
    })?;
    file.write_all(content().as_bytes()).map_err(|e| format!("writing {}: {e}", path.display()))?;
    Ok(true)
}
