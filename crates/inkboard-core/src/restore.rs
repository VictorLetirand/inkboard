//! Local restore points: full copies of a board kept in a folder, listed and purged by this module.
//!
//! Nothing here reads a clock or knows a global folder: the caller gives the root folder and the time (seconds since the Unix epoch).
//! Layout: `<root>/<board key>/<kind>-<time>-<n>.inkboard.json`, one sub-folder per board (see [`board_key`]).

use crate::model::Document;
use crate::serial::{self, LoadError};
use std::path::{Path, PathBuf};

/// Restore points kept per board and per kind.
pub const KEEP: usize = 20;
/// Sub-folder shared by the boards that were never saved.
pub const UNTITLED: &str = "untitled";
/// A point dated more than this after the one just written is taken for one made while the clock was ahead (and is purged first);
/// a point another process wrote a moment ago is not. Also the age after which an empty reserved file is swept.
pub const MARGIN_SECS: u64 = 300;

const MANUAL_PREFIX: &str = "manual-";
const AUTO_PREFIX: &str = "auto-";
const SUFFIX: &str = ".inkboard.json";

/// Who made a restore point.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Manual,
    Auto,
}

impl Kind {
    fn prefix(self) -> &'static str {
        match self {
            Kind::Manual => MANUAL_PREFIX,
            Kind::Auto => AUTO_PREFIX,
        }
    }
}

/// A restore point file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Point {
    pub path: PathBuf,
    pub kind: Kind,
    /// Creation time, seconds since the Unix epoch.
    pub time: u64,
    seq: u32,
}

/// What the list shows about a readable point.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Summary {
    pub name: String,
    pub pages: usize,
}

/// A point of the list, with its summary or the reason it cannot be used.
#[derive(Debug)]
pub struct Entry {
    pub point: Point,
    pub summary: Result<Summary, LoadError>,
}

fn fnv1a(text: &str) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in text.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash
}

/// Stable key of a board: `untitled` without a file, otherwise a hash of its absolute path written here (FNV-1a, 64 bits),
/// so that it never changes between versions of the program or of the standard library, and two relative paths
/// that name different files never meet.
#[must_use]
pub fn board_key(path: Option<&Path>) -> String {
    let Some(path) = path else { return UNTITLED.to_owned() };
    let absolute = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    format!("b-{:016x}", fnv1a(&absolute.to_string_lossy()))
}

/// Folder of the restore points of a board.
#[must_use]
pub fn board_dir(root: &Path, key: &str) -> PathBuf {
    root.join(key)
}

fn file_name(kind: Kind, time: u64, seq: u32) -> String {
    format!("{}{time:012}-{seq:03}{SUFFIX}", kind.prefix())
}

/// Reads a file name written by [`file_name`]; anything else is not a restore point.
fn parse_name(name: &str) -> Option<(Kind, u64, u32)> {
    let (kind, rest) = if let Some(rest) = name.strip_prefix(MANUAL_PREFIX) { (Kind::Manual, rest) } else { (Kind::Auto, name.strip_prefix(AUTO_PREFIX)?) };
    let (time, seq) = rest.strip_suffix(SUFFIX)?.split_once('-')?;
    let digits = |s: &str, len: usize| s.len() == len && s.bytes().all(|b| b.is_ascii_digit());
    if !digits(time, 12) || !digits(seq, 3) {
        return None;
    }
    Some((kind, time.parse().ok()?, seq.parse().ok()?))
}

fn point_at(dir: &Path, name: &str) -> Option<Point> {
    let (kind, time, seq) = parse_name(name)?;
    Some(Point { path: dir.join(name), kind, time, seq })
}

/// The restore points of a board, newest first. A missing folder is an empty list; files that are not restore points are ignored.
///
/// # Errors
///
/// The I/O error of reading an existing folder.
pub fn points(root: &Path, key: &str) -> std::io::Result<Vec<Point>> {
    let dir = board_dir(root, key);
    let read = match std::fs::read_dir(&dir) {
        Ok(read) => read,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    let mut found: Vec<Point> = Vec::new();
    for item in read {
        let item = item?;
        if !item.file_type()?.is_file() {
            continue;
        }
        if let Some(point) = item.file_name().to_str().and_then(|name| point_at(&dir, name)) {
            // an empty file is a name reserved by a writer that is still at work (or was killed): not a point yet
            if item.metadata().is_ok_and(|m| m.len() > 0) {
                found.push(point);
            }
        }
    }
    found.sort_by_key(|p| std::cmp::Reverse((p.time, p.seq)));
    Ok(found)
}

/// Removes the empty files left by writers killed between reserving their name and renaming their file: those whose name is at least
/// [`MARGIN_SECS`] older than `now`. Younger ones may still be written.
fn sweep_stale(root: &Path, key: &str, now: u64) {
    let dir = board_dir(root, key);
    let Ok(read) = std::fs::read_dir(&dir) else { return };
    for item in read.flatten() {
        let stale = item.file_name().to_str().and_then(|name| point_at(&dir, name)).is_some_and(|p| p.time + MARGIN_SECS <= now);
        if stale && item.metadata().is_ok_and(|m| m.is_file() && m.len() == 0) {
            let _ = std::fs::remove_file(item.path());
        }
    }
}

/// Like [`points`], each with the name and page count of its board, or the reason it cannot be read (corrupt, too recent).
///
/// # Errors
///
/// The I/O error of reading an existing folder; an unreadable point is reported in its entry instead.
pub fn list(root: &Path, key: &str) -> std::io::Result<Vec<Entry>> {
    list_cached(root, key, &mut SummaryCache::default())
}

/// What was read about the points already listed, so that listing again reads only the new ones. A point file is never modified once
/// written, so its size and modification time tell whether the summary is still good.
#[derive(Debug, Default)]
pub struct SummaryCache {
    known: std::collections::HashMap<PathBuf, (u64, Option<std::time::SystemTime>, Summary)>,
}

/// [`list`] through a [`SummaryCache`]; only readable points are cached (a damaged one is read again, and shown again as damaged).
///
/// # Errors
///
/// The I/O error of reading an existing folder.
pub fn list_cached(root: &Path, key: &str, cache: &mut SummaryCache) -> std::io::Result<Vec<Entry>> {
    let listed = points(root, key)?;
    cache.known.retain(|path, _| listed.iter().any(|p| &p.path == path));
    Ok(listed
        .into_iter()
        .map(|point| {
            let stamp = std::fs::metadata(&point.path).ok().map(|m| (m.len(), m.modified().ok()));
            if let (Some((len, modified)), Some((cached_len, cached_modified, summary))) = (stamp, cache.known.get(&point.path))
                && len == *cached_len
                && modified == *cached_modified
            {
                return Entry { summary: Ok(summary.clone()), point };
            }
            let summary = summarize(&point.path);
            if let (Ok(summary), Some((len, modified))) = (&summary, stamp) {
                cache.known.insert(point.path.clone(), (len, modified, summary.clone()));
            }
            Entry { point, summary }
        })
        .collect())
}

#[derive(serde::Deserialize)]
struct LightEnvelope {
    format: String,
    version: u32,
    document: LightDocument,
}

#[derive(serde::Deserialize)]
struct LightDocument {
    name: String,
    pages: Vec<serde::de::IgnoredAny>,
}

/// The name and page count of a point, checked as far as the list needs: the file is scanned as JSON but the pages and the images
/// are skipped, never built. A point that passes can still fail to open if its content is damaged deeper down: opening reports it.
fn summarize(path: &Path) -> Result<Summary, LoadError> {
    let text = std::fs::read_to_string(path)?;
    let light: LightEnvelope = serde_json::from_str(serial::strip_bom(&text))?;
    if !serial::is_native_format(&light.format) {
        return Err(LoadError::WrongFormat(light.format));
    }
    if light.version > serial::VERSION {
        return Err(LoadError::TooNew(light.version));
    }
    Ok(Summary { name: light.document.name, pages: light.document.pages.len() })
}

/// Reads the board of a point.
///
/// # Errors
///
/// [`LoadError`] when the file cannot be read or is not a board of this version or older.
pub fn load(point: &Point) -> Result<Document, LoadError> {
    serial::load(&point.path)
}

/// Saves atomically; a failure also removes the partial temporary file the save may have left.
fn write_point(doc: &Document, path: &Path) -> Result<(), LoadError> {
    serial::save(doc, path).inspect_err(|_| {
        let _ = std::fs::remove_file(path.with_extension("tmp-save"));
    })
}

/// Writes a restore point (atomically), then purges the old ones of the board (see [`purge`]; a failed purge does not fail the creation).
/// The new point is never the one purged, whatever its time.
/// Two points of the same second get distinct names.
///
/// # Errors
///
/// [`LoadError::Io`] when the folder cannot be created or the file cannot be written; nothing is left half-written under a point name.
pub fn create(root: &Path, key: &str, doc: &Document, kind: Kind, now: u64) -> Result<Point, LoadError> {
    create_sparing(root, key, doc, kind, now, None)
}

/// [`create`], also sparing `spare` (the point being opened) from the purge that follows.
///
/// # Errors
///
/// As [`create`].
pub fn create_sparing(root: &Path, key: &str, doc: &Document, kind: Kind, now: u64, spare: Option<&Point>) -> Result<Point, LoadError> {
    let dir = board_dir(root, key);
    std::fs::create_dir_all(&dir)?;
    let mut seq = 0;
    let point = loop {
        let path = dir.join(file_name(kind, now, seq));
        // the name is reserved by creating the file: another process writing in the same second takes the next one
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(_) => break Point { path, kind, time: now, seq },
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e.into()),
        }
        seq += 1;
        if seq > 999 {
            return Err(LoadError::Io(std::io::Error::new(std::io::ErrorKind::AlreadyExists, "too many restore points in the same second")));
        }
    };
    if let Err(e) = write_point(doc, &point.path) {
        let _ = std::fs::remove_file(&point.path);
        return Err(e);
    }
    sweep_stale(root, key, now);
    let _ = purge_sparing(root, key, Some(&point), spare);
    Ok(point)
}

/// Keeps the [`KEEP`] newest points of each kind; deletes the others. Only files recognised as restore points by their name are touched.
///
/// # Errors
///
/// The I/O error of listing the folder or of the first deletion that fails (the others are still attempted).
pub fn purge(root: &Path, key: &str) -> std::io::Result<usize> {
    purge_sparing(root, key, None, None)
}

/// [`purge`], sparing `new` and `opened` (each counted among the [`KEEP`] of its kind) wherever they fall in the order.
/// When `new` is given, the points dated more than [`MARGIN_SECS`] after it (a clock that was ahead) go first, the furthest in the future first, then the oldest.
fn purge_sparing(root: &Path, key: &str, new: Option<&Point>, opened: Option<&Point>) -> std::io::Result<usize> {
    let all = points(root, key)?;
    let spared = |p: &Point| new.is_some_and(|n| n.path == p.path) || opened.is_some_and(|o| o.path == p.path);
    let mut removed = 0;
    let mut first_error = None;
    for kind in [Kind::Manual, Kind::Auto] {
        let (kept_anyway, others): (Vec<&Point>, Vec<&Point>) = all.iter().filter(|p| p.kind == kind).partition(|p| spared(p));
        let excess = others.len().saturating_sub(KEEP.saturating_sub(kept_anyway.len()));
        // `others` is newest first: the points after `new` come first in it, the oldest are at its end
        let (later, earlier): (Vec<&Point>, Vec<&Point>) = others.into_iter().partition(|p| new.is_some_and(|n| p.time > n.time.saturating_add(MARGIN_SECS)));
        for point in later.into_iter().chain(earlier.into_iter().rev()).take(excess) {
            match std::fs::remove_file(&point.path) {
                Ok(()) => removed += 1,
                Err(e) => {
                    first_error.get_or_insert(e);
                }
            }
        }
    }
    first_error.map_or(Ok(removed), Err)
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::Frame;
    use crate::model::{BoxGeom, ImageObj, Kind as ObjKind, Label, Object};
    use crate::style::Style;

    struct Dir(PathBuf);
    impl Dir {
        fn new() -> Self {
            let dir = std::env::temp_dir().join(format!("inkboard-restore-{}", crate::model::Id::new()));
            std::fs::create_dir_all(&dir).unwrap();
            Dir(dir)
        }
    }
    impl Drop for Dir {
        fn drop(&mut self) {
            std::fs::remove_dir_all(&self.0).ok();
        }
    }

    fn doc_with_image() -> Document {
        let mut doc = Document::new("Plan");
        let asset = doc.add_asset("image/png", vec![9, 8, 7, 6, 5]);
        let image = Object::new(
            ObjKind::Image(ImageObj { frame: Frame::new(0.0, 0.0, 40.0, 40.0), asset, latex: None, mono: false, recolor: Vec::new() }),
            Style::default(),
        );
        doc.pages[0].objects.push(image);
        doc.pages[0].objects.push(Object::new_box(BoxGeom::Rect, Frame::new(50.0, 0.0, 20.0, 20.0), Style::default(), Label::default()));
        doc
    }

    #[test]
    fn a_point_is_read_back_identical_images_included() {
        let dir = Dir::new();
        let doc = doc_with_image();
        let point = create(&dir.0, "k", &doc, Kind::Manual, 1_000).unwrap();
        assert_eq!(load(&point).unwrap(), doc);
        let listed = list(&dir.0, "k").unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].summary.as_ref().unwrap(), &Summary { name: "Plan".into(), pages: 1 });
    }

    #[test]
    fn points_are_listed_newest_first_with_their_kind() {
        let dir = Dir::new();
        let doc = Document::new("a");
        create(&dir.0, "k", &doc, Kind::Auto, 100).unwrap();
        create(&dir.0, "k", &doc, Kind::Manual, 300).unwrap();
        create(&dir.0, "k", &doc, Kind::Auto, 200).unwrap();
        create(&dir.0, "k", &doc, Kind::Auto, 200).unwrap();
        let got: Vec<(u64, Kind)> = points(&dir.0, "k").unwrap().iter().map(|p| (p.time, p.kind)).collect();
        assert_eq!(got, [(300, Kind::Manual), (200, Kind::Auto), (200, Kind::Auto), (100, Kind::Auto)]);
    }

    #[test]
    fn the_twenty_newest_of_each_kind_are_kept() {
        let dir = Dir::new();
        let doc = Document::new("a");
        for t in 0..25 {
            create(&dir.0, "k", &doc, Kind::Manual, 1_000 + t).unwrap();
            create(&dir.0, "k", &doc, Kind::Auto, 2_000 + t).unwrap();
        }
        let all = points(&dir.0, "k").unwrap();
        let manual: Vec<u64> = all.iter().filter(|p| p.kind == Kind::Manual).map(|p| p.time).collect();
        let auto: Vec<u64> = all.iter().filter(|p| p.kind == Kind::Auto).map(|p| p.time).collect();
        assert_eq!((manual.len(), auto.len()), (KEEP, KEEP));
        assert_eq!(manual.first(), Some(&1_024));
        assert_eq!(manual.last(), Some(&1_005));
        assert_eq!(auto.last(), Some(&2_005));
    }

    #[test]
    fn purge_never_deletes_a_foreign_file() {
        let dir = Dir::new();
        let doc = Document::new("a");
        let board = board_dir(&dir.0, "k");
        std::fs::create_dir_all(board.join("manual-sub")).unwrap();
        let foreign = [
            "notes.txt",
            "manual-notes.inkboard.json",
            "manual-000000000001-1.inkboard.json",
            "auto-000000000001-001.inkboard.tmp-save",
            "my board.inkboard.json",
            "manual-00000000000x-001.inkboard.json",
        ];
        for name in foreign {
            std::fs::write(board.join(name), "keep me").unwrap();
        }
        for t in 0..30 {
            create(&dir.0, "k", &doc, Kind::Manual, 10 + t).unwrap();
        }
        assert_eq!(points(&dir.0, "k").unwrap().len(), KEEP);
        for name in foreign {
            assert_eq!(std::fs::read_to_string(board.join(name)).unwrap(), "keep me", "{name} was touched");
        }
        assert!(board.join("manual-sub").is_dir());
    }

    #[test]
    fn purge_only_looks_in_the_folder_of_the_board() {
        let dir = Dir::new();
        let doc = Document::new("a");
        for t in 0..25 {
            create(&dir.0, "other", &doc, Kind::Manual, t).unwrap();
        }
        assert_eq!(purge(&dir.0, "k").unwrap(), 0);
        assert_eq!(points(&dir.0, "other").unwrap().len(), KEEP);
    }

    #[test]
    fn the_key_is_stable_and_untitled_boards_share_one_folder() {
        assert_eq!(board_key(None), "untitled");
        assert_eq!(format!("{:016x}", fnv1a("")), "cbf29ce484222325");
        assert_eq!(format!("{:016x}", fnv1a("a")), "af63dc4c8601ec8c");
        assert_eq!(board_key(Some(Path::new("/x/y.inkboard.json"))), board_key(Some(Path::new("/x/y.inkboard.json"))));
        assert_ne!(board_key(Some(Path::new("/x/y.inkboard.json"))), board_key(Some(Path::new("/x/z.inkboard.json"))));
    }

    #[test]
    fn a_corrupt_or_too_recent_point_is_reported_and_the_others_stay_usable() {
        let dir = Dir::new();
        let doc = Document::new("good");
        create(&dir.0, "k", &doc, Kind::Manual, 100).unwrap();
        let board = board_dir(&dir.0, "k");
        std::fs::write(board.join(file_name(Kind::Manual, 200, 0)), "{ not json").unwrap();
        std::fs::write(board.join(file_name(Kind::Auto, 300, 0)), r#"{"format":"inkboard","version":99,"document":{"name":"x","pages":[]}}"#).unwrap();
        let listed = list(&dir.0, "k").unwrap();
        assert_eq!(listed.len(), 3);
        assert!(matches!(listed[0].summary, Err(LoadError::TooNew(99))));
        assert!(matches!(listed[1].summary, Err(LoadError::Json(_))));
        assert_eq!(listed[2].summary.as_ref().unwrap().name, "good");
    }

    #[test]
    fn a_missing_folder_is_an_empty_list_and_an_unwritable_one_is_an_error() {
        let dir = Dir::new();
        assert!(points(&dir.0, "nothing").unwrap().is_empty());
        let blocker = dir.0.join("file");
        std::fs::write(&blocker, "x").unwrap();
        let err = create(&blocker, "k", &Document::new("a"), Kind::Manual, 1);
        assert!(matches!(err, Err(LoadError::Io(_))));
    }

    #[test]
    fn the_point_just_written_is_never_purged_even_with_an_earlier_time() {
        let dir = Dir::new();
        let doc = Document::new("a");
        for t in 0..KEEP as u64 {
            create(&dir.0, "k", &doc, Kind::Manual, 1_000 + t).unwrap();
        }
        let point = create(&dir.0, "k", &doc, Kind::Manual, 500).unwrap();
        assert!(point.path.exists(), "the point that was just created is gone");
        let times: Vec<u64> = points(&dir.0, "k").unwrap().iter().map(|p| p.time).collect();
        assert_eq!(times.len(), KEEP);
        assert!(times.contains(&500));
        // the others are all dated after the new point: the furthest in the future goes first (second review)
        assert!(!times.contains(&1_019) && times.contains(&1_000), "{times:?}");
    }

    #[test]
    fn a_failed_write_leaves_no_partial_file_behind() {
        let dir = Dir::new();
        let target = dir.0.join("manual-000000000001-000.inkboard.json");
        std::fs::create_dir_all(target.join("not-empty")).unwrap();
        assert!(write_point(&Document::new("a"), &target).is_err());
        assert!(!target.with_extension("tmp-save").exists(), "the partial temporary file stayed");
    }

    #[test]
    fn the_key_comes_from_the_absolute_path() {
        let relative = Path::new("plan.inkboard");
        let absolute = std::path::absolute(relative).unwrap();
        assert_eq!(board_key(Some(relative)), board_key(Some(&absolute)));
        assert_ne!(board_key(Some(Path::new("a/plan.inkboard"))), board_key(Some(Path::new("b/plan.inkboard"))));
    }

    #[test]
    fn points_dated_after_the_new_one_are_purged_first() {
        let dir = Dir::new();
        let doc = Document::new("a");
        for t in 0..KEEP as u64 {
            create(&dir.0, "k", &doc, Kind::Auto, 6_000 + t).unwrap();
        }
        let point = create(&dir.0, "k", &doc, Kind::Auto, 1_000).unwrap();
        let times: Vec<u64> = points(&dir.0, "k").unwrap().iter().map(|p| p.time).collect();
        assert_eq!(times.len(), KEEP);
        assert!(point.path.exists());
        assert!(times.contains(&6_000), "an old point went before the ones dated in the future: {times:?}");
        assert!(!times.contains(&6_019), "the furthest in the future should go first: {times:?}");
    }

    #[test]
    fn processes_writing_in_the_same_second_never_share_a_name() {
        let dir = Dir::new();
        let doc = Document::new("a");
        let threads: Vec<_> = (0..8)
            .map(|_| {
                let (root, doc) = (dir.0.clone(), doc.clone());
                std::thread::spawn(move || (0..2).map(|_| create(&root, "k", &doc, Kind::Auto, 1_000).unwrap().path).collect::<Vec<_>>())
            })
            .collect();
        let mut paths: Vec<PathBuf> = threads.into_iter().flat_map(|t| t.join().unwrap()).collect();
        paths.sort();
        paths.dedup();
        assert_eq!(paths.len(), 16, "two writers chose the same name");
        assert_eq!(points(&dir.0, "k").unwrap().len(), 16);
        assert!(list(&dir.0, "k").unwrap().iter().all(|e| e.summary.is_ok()), "a point was overwritten or left half-written");
    }

    #[test]
    fn the_list_reads_only_the_name_and_the_page_count() {
        let dir = Dir::new();
        let board = board_dir(&dir.0, "k");
        std::fs::create_dir_all(&board).unwrap();
        // valid JSON whose pages are not boards pages: a full load would refuse it, the list does not build them
        let text = r#"{"format":"inkboard","version":2,"document":{"name":"Light","pages":[{"x":1},{"y":2}],"assets":{"a":"not base64 at all"}}}"#;
        std::fs::write(board.join(file_name(Kind::Manual, 10, 0)), text).unwrap();
        let listed = list(&dir.0, "k").unwrap();
        assert_eq!(listed[0].summary.as_ref().unwrap(), &Summary { name: "Light".into(), pages: 2 });
        assert!(load(&listed[0].point).is_err(), "opening still checks the whole board");
    }

    #[test]
    fn the_cache_skips_points_it_already_read_and_rereads_changed_ones() {
        let dir = Dir::new();
        let point = create(&dir.0, "k", &Document::new("first"), Kind::Manual, 10).unwrap();
        let mut cache = SummaryCache::default();
        assert_eq!(list_cached(&dir.0, "k", &mut cache).unwrap()[0].summary.as_ref().unwrap().name, "first");
        // same size and modification time: the cached summary is used (the content is not read again)
        let modified = std::fs::metadata(&point.path).unwrap().modified().unwrap();
        let text = std::fs::read_to_string(&point.path).unwrap().replace("first", "FIRST");
        std::fs::write(&point.path, &text).unwrap();
        std::fs::File::options().write(true).open(&point.path).unwrap().set_modified(modified).unwrap();
        assert_eq!(list_cached(&dir.0, "k", &mut cache).unwrap()[0].summary.as_ref().unwrap().name, "first");
        // another size: read again
        std::fs::write(&point.path, text.replace("FIRST", "FIRST AND MORE")).unwrap();
        assert_eq!(list_cached(&dir.0, "k", &mut cache).unwrap()[0].summary.as_ref().unwrap().name, "FIRST AND MORE");
        // a removed point leaves the cache
        std::fs::remove_file(&point.path).unwrap();
        assert!(list_cached(&dir.0, "k", &mut cache).unwrap().is_empty());
        assert!(cache.known.is_empty());
    }

    #[test]
    fn a_failed_creation_leaves_neither_the_reserved_name_nor_a_partial_file() {
        let dir = Dir::new();
        let board = board_dir(&dir.0, "k");
        // a folder where the temporary file must go: the write fails after the name was reserved
        std::fs::create_dir_all(board.join(file_name(Kind::Manual, 10, 0).replace(".json", ".tmp-save"))).unwrap();
        assert!(create(&dir.0, "k", &Document::new("a"), Kind::Manual, 10).is_err());
        assert!(points(&dir.0, "k").unwrap().is_empty(), "the reserved name was left behind");
    }

    #[test]
    fn an_empty_reserved_point_is_not_counted_and_a_stale_one_is_removed() {
        let dir = Dir::new();
        let doc = Document::new("a");
        let board = board_dir(&dir.0, "k");
        for t in 0..KEEP as u64 {
            create(&dir.0, "k", &doc, Kind::Manual, 10_000 + t).unwrap();
        }
        // a writer killed between reserving its name and renaming its file leaves an empty point
        let stale = board.join(file_name(Kind::Manual, 1_000, 0));
        let fresh = board.join(file_name(Kind::Manual, 10_000 + 5_000, 7));
        std::fs::write(&stale, "").unwrap();
        std::fs::write(&fresh, "").unwrap();
        assert_eq!(points(&dir.0, "k").unwrap().len(), KEEP, "an empty point counts");
        assert!(list(&dir.0, "k").unwrap().iter().all(|e| e.summary.is_ok()), "an empty point is listed as damaged");
        // the next creation keeps the 20 real points (and itself), and sweeps the old empty file only
        let point = create(&dir.0, "k", &doc, Kind::Manual, 15_100).unwrap();
        assert!(point.path.exists());
        let real = points(&dir.0, "k").unwrap();
        assert_eq!(real.len(), KEEP);
        assert!(
            real.iter().any(|p| p.time == 10_019),
            "a real point went to make room for an empty one: {:?}",
            real.iter().map(|p| p.time).collect::<Vec<_>>()
        );
        assert!(!stale.exists(), "an empty point older than a few minutes stays");
        assert!(fresh.exists(), "a reservation that may still be written was removed");
    }

    #[test]
    fn a_point_written_a_moment_later_by_another_process_is_not_future() {
        let dir = Dir::new();
        let doc = Document::new("a");
        for t in 0..KEEP as u64 {
            create(&dir.0, "k", &doc, Kind::Manual, 1_000 + t).unwrap();
        }
        // the new point is in the middle of the others, a few seconds apart: the oldest goes, not the latest
        let point = create(&dir.0, "k", &doc, Kind::Manual, 1_010).unwrap();
        let times: Vec<u64> = points(&dir.0, "k").unwrap().iter().map(|p| p.time).collect();
        assert!(point.path.exists());
        assert!(times.contains(&1_019), "a point written just after was treated as dated in the future: {times:?}");
        assert!(!times.contains(&1_000), "{times:?}");
    }
}
