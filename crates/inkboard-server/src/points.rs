//! The restore points of the served boards, written before the agent changes them, and putting one back while the server is stopped.
//!
//! They are in `.inkboard-server/restore/` beside the boards, one folder per board named after its absolute path.

use crate::folder::{KEPT_DIR, LOCK_FILE, date_stamp, make_folders, plain_or_absent};
use crate::save::write_board;
use crate::state::{beside, lock, lock_file};
use anyhow::{Context, Result, anyhow, bail};
use inkboard_core::restore::{self, Kind, Point};
use inkboard_core::serial;
use std::fs::OpenOptions;
use std::io::Write as _;
use std::path::{Path, PathBuf};

fn folder_of(board: &Path) -> &Path {
    board.parent().unwrap_or_else(|| Path::new(""))
}

fn root(board: &Path) -> PathBuf {
    folder_of(board).join(KEPT_DIR).join("restore")
}

/// The folder of the points of `board`, made if need be; links in the way are not followed.
fn points_folder(board: &Path) -> std::io::Result<PathBuf> {
    make_folders(folder_of(board), &[KEPT_DIR, "restore", &restore::board_key(Some(board))])
}

/// Writes a point holding `doc`, sparing `spare` from the removal of the old ones.
pub(crate) fn write(board: &Path, doc: &inkboard_core::model::Document, now: u64, spare: Option<&Point>) -> Result<Point> {
    points_folder(board)?;
    Ok(restore::create_sparing(&root(board), &restore::board_key(Some(board)), doc, Kind::Auto, now, spare)?)
}

fn file_name(point: &Point) -> String {
    point.path.file_name().map_or_else(String::new, |n| n.to_string_lossy().into_owned())
}

/// `2027-01-15 08:00:00 UTC`.
fn when(seconds: u64) -> String {
    let stamp = date_stamp(seconds);
    format!("{}-{}-{} {}:{}:{} UTC", &stamp[..4], &stamp[4..6], &stamp[6..8], &stamp[9..11], &stamp[11..13], &stamp[13..])
}

fn check_board(board: &Path) -> Result<()> {
    let name = board.file_name().and_then(|n| n.to_str()).unwrap_or_default().to_lowercase();
    if board.is_dir() || !serial::is_native_name(&name) {
        bail!("name the .inkboard file of one board, not {}", board.display());
    }
    plain_or_absent(board)
}

/// The points of `board`, newest first, one line each. Nothing a board holds is shown: guests wrote it.
///
/// # Errors
/// When `board` is not a board file or its points cannot be listed.
pub fn list(board: &Path) -> Result<Vec<String>> {
    check_board(board)?;
    let points = restore::points(&root(board), &restore::board_key(Some(board))).context("cannot list the restore points")?;
    if points.is_empty() {
        return Ok(vec![format!("no restore point for {} (looked in {})", board.display(), root(board).display())]);
    }
    Ok(points
        .iter()
        .map(|point| {
            let holds = restore::load(point).map_or_else(
                |_| "cannot be read".to_owned(),
                |doc| format!("{} page(s), {} object(s)", doc.pages.len(), doc.pages.iter().map(|p| p.objects.len()).sum::<usize>()),
            );
            format!("{}  {}  {holds}", file_name(point), when(point.time))
        })
        .collect())
}

/// Puts the point `name` back as the board, which no server may be serving. What the file held is kept first.
///
/// # Errors
/// When a server holds the board or its folder, there is no such point, or something cannot be read or written: the board is then
/// left as it was.
pub fn restore(board: &Path, name: &str, now: u64) -> Result<Vec<String>> {
    check_board(board)?;
    plain_or_absent(&beside(board, ".lock"))?;
    let _board_lock = lock(board).context("stop the server first")?;
    let folder = folder_of(board);
    let folder_lock = folder.join(LOCK_FILE);
    let _folder_lock = if std::fs::symlink_metadata(&folder_lock).is_ok() {
        plain_or_absent(&folder_lock)?;
        Some(lock_file(&folder_lock, if folder.as_os_str().is_empty() { Path::new(".") } else { folder }).context("stop the server first")?)
    } else {
        None
    };
    // only a name of the list: never a path
    let point = restore::points(&root(board), &restore::board_key(Some(board)))
        .context("cannot list the restore points")?
        .into_iter()
        .find(|p| file_name(p) == name)
        .ok_or_else(|| anyhow!("{} has no restore point of that name (`inkboard-server restore <board>` lists them)", board.display()))?;
    let doc = restore::load(&point).context("that restore point cannot be read")?;
    let mut said = Vec::new();
    if std::fs::symlink_metadata(board).is_ok() {
        if let Ok(current) = serial::load(board) {
            let kept = restore::create_sparing(&root(board), &restore::board_key(Some(board)), &current, Kind::Auto, now, Some(&point))
                .context("the board as it is could not be kept")?;
            said.push(format!("the board as it was is kept as {}", file_name(&kept)));
        } else {
            let kept = keep_damaged(board, now).context("the board as it is could not be kept")?;
            said.push(format!("the board could not be read: its file is kept as {}", kept.display()));
        }
    }
    write_board(&doc, board).with_context(|| format!("cannot write {}", board.display()))?;
    said.push(format!("restored {} from {name}", board.display()));
    Ok(said)
}

/// A copy of a file that is not a board that can be read, among the points but not one of them: it is never removed.
fn keep_damaged(board: &Path, now: u64) -> Result<PathBuf> {
    let bytes = std::fs::read(board)?;
    let folder = points_folder(board)?;
    let mut n = 0u32;
    loop {
        let path = folder.join(format!("damaged-{}-{n}.inkboard", date_stamp(now)));
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(mut file) => {
                file.write_all(&bytes)?;
                file.sync_all()?;
                return Ok(path);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && n < 999 => n += 1,
            Err(e) => return Err(e.into()),
        }
    }
}
