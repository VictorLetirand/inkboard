//! A local folder kept in step with a [`Storage`] (a bucket, later): the server goes on working on its folder, nothing in it
//! changes, and what it writes is copied to the storage. At the next start on an empty disk, the folder is filled from the storage.
//!
//! One writer: the copy is trusted at the start, then only this mirror writes to it. Another writer is not merged with: it is
//! noticed (a version that changed) and reported, and the board concerned is left alone on both sides.
//!
//! A folder that remembers the versions seen at its last pass (see [`Mirror::remembering`]) can tell an old copy from a changed
//! one: what has not changed since is replaced by the newer copy of the storage, or put aside when the storage no longer has it.

use crate::{Condition, LocalFolder, Storage, StorageError, Version};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::PathBuf;

/// What one pass did.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Report {
    pub uploaded: Vec<String>,
    pub downloaded: Vec<String>,
    pub deleted: Vec<String>,
    /// Changed on both sides (or by someone else): left as they are, said once, and not copied until the start after.
    pub conflicts: Vec<String>,
    /// Will be tried again by the next pass.
    pub failed: Vec<(String, String)>,
    pub notes: Vec<String>,
}

impl Report {
    /// Whether the pass found anything to say.
    #[must_use]
    pub fn is_quiet(&self) -> bool {
        *self == Self::default()
    }
}

/// The versions seen the last time an object was in step on both sides.
#[derive(Debug, Clone)]
struct Known {
    local: Version,
    remote: Version,
}

/// What the folder remembers of its last pass.
const STATE_FILE: &str = ".mirror-state";
/// Where what the storage no longer has is put, never deleted.
const ASIDE: &str = ".mirror-aside/";

/// Local lock and probe files are the business of the folder, not of the storage.
fn mirrored(name: &str) -> bool {
    let local_only = |ext: &str| std::path::Path::new(name).extension().is_some_and(|e| e.eq_ignore_ascii_case(ext));
    // `leases/` is the business of whoever holds the right to work on the copy
    !(local_only("lock") || local_only("probe") || name.starts_with("leases/") || name == STATE_FILE || name.starts_with(ASIDE))
}

#[derive(Debug)]
pub struct Mirror {
    local: LocalFolder,
    remote: Box<dyn Storage>,
    known: BTreeMap<String, Known>,
    diverged: BTreeSet<String>,
    /// The destination this folder is bound to, and what was seen at its last pass (empty when it was another destination).
    destination: Option<String>,
    previous: BTreeMap<String, Known>,
}

impl Mirror {
    /// # Errors
    /// When `dir` is not a folder.
    pub fn new(dir: impl Into<PathBuf>, remote: Box<dyn Storage>) -> Result<Self, StorageError> {
        Ok(Self { local: LocalFolder::new(dir)?, remote, known: BTreeMap::new(), diverged: BTreeSet::new(), destination: None, previous: BTreeMap::new() })
    }

    /// Makes the folder remember, in a file of its own that is not copied, what it saw at each pass, for the destination named
    /// `destination`. What was remembered for another destination is ignored.
    #[must_use]
    pub fn remembering(mut self, destination: &str) -> Self {
        self.previous =
            self.local.get(STATE_FILE).ok().and_then(|s| String::from_utf8(s.bytes).ok()).map_or_else(BTreeMap::new, |text| parse_state(&text, destination));
        self.destination = Some(destination.to_owned());
        self
    }

    fn save_state(&self, report: &mut Report) {
        let Some(to) = &self.destination else { return };
        let mut text = format!("{to}\n");
        for (name, k) in &self.known {
            if [name, &k.local.0, &k.remote.0].iter().all(|s| !s.contains(['\t', '\n', '\r'])) {
                let _ = writeln!(text, "{name}\t{}\t{}", k.local.0, k.remote.0);
            }
        }
        if let Err(e) = self.local.put(STATE_FILE, text.as_bytes(), &Condition::Any) {
            report.notes.push(format!("what the folder saw could not be remembered: {e}"));
        }
    }

    /// Puts aside what the storage no longer has and the folder did not change since the last pass.
    fn put_aside_what_the_storage_lost(&mut self, listed: &BTreeSet<String>, report: &mut Report) {
        // an empty storage is a new or a wrong one, not a reason to move a whole folder away
        if listed.is_empty() {
            return;
        }
        for (name, k) in std::mem::take(&mut self.previous) {
            if listed.contains(&name) || !mirrored(&name) {
                continue;
            }
            let Ok(here) = self.local.get(&name) else { continue };
            if here.version != k.local {
                continue;
            }
            let moved = self.local.put(&format!("{ASIDE}{name}"), &here.bytes, &Condition::Any).and_then(|_| self.local.delete(&name, Some(&here.version)));
            match moved {
                Ok(()) => report.notes.push(format!("{name} is no longer in the storage: the copy of the folder was put aside in {ASIDE}")),
                Err(e) => report.failed.push((name, e.to_string())),
            }
        }
    }

    /// Brings to the folder what the storage holds and the folder does not. Nothing local is ever replaced or removed: what differs is
    /// a conflict. Call it once, before the folder is served.
    ///
    /// # Errors
    /// When the storage cannot be listed (nothing is then known of it: do not start serving a folder that is meant to come from it).
    pub fn pull(&mut self) -> Result<Report, StorageError> {
        let mut report = Report::default();
        let listed: Vec<_> = self.remote.list("")?.into_iter().filter(|e| mirrored(&e.name)).collect();
        let names: BTreeSet<String> = listed.iter().map(|e| e.name.clone()).collect();
        for entry in listed {
            let name = entry.name;
            let step = (|| -> Result<(), StorageError> {
                let remote = self.remote.get(&name)?;
                match self.local.get(&name) {
                    Err(StorageError::NotFound(_)) => {
                        let local = self.local.put(&name, &remote.bytes, &Condition::IfAbsent)?;
                        self.known.insert(name.clone(), Known { local, remote: remote.version });
                        report.downloaded.push(name.clone());
                    }
                    Ok(here) if here.bytes == remote.bytes => {
                        self.known.insert(name.clone(), Known { local: here.version, remote: remote.version });
                    }
                    Ok(here) if self.previous.get(&name).is_some_and(|k| k.local == here.version) => {
                        // not changed here since the last pass: the storage has a newer one
                        let local = self.local.put(&name, &remote.bytes, &Condition::IfVersion(here.version))?;
                        self.known.insert(name.clone(), Known { local, remote: remote.version });
                        report.downloaded.push(name.clone());
                    }
                    Ok(_) => {
                        self.diverged.insert(name.clone());
                        report.conflicts.push(name.clone());
                    }
                    Err(e) => return Err(e),
                }
                Ok(())
            })();
            if let Err(e) = step {
                report.failed.push((name, e.to_string()));
            }
        }
        if report.failed.is_empty() {
            self.put_aside_what_the_storage_lost(&names, &mut report);
        }
        self.previous.clear();
        self.save_state(&mut report);
        Ok(report)
    }

    /// Copies to the storage what changed in the folder since the last pass, and removes from it what was removed.
    ///
    /// # Errors
    /// When the folder cannot be listed. A failure on one object is in the report and the object is tried again next time.
    pub fn push(&mut self) -> Result<Report, StorageError> {
        self.push_while(&|| true)
    }

    /// As [`Mirror::push`], asking `may` before every write to the storage: once it says no, the pass ends and nothing more is
    /// written.
    ///
    /// # Errors
    /// As [`Mirror::push`].
    pub fn push_while(&mut self, may: &dyn Fn() -> bool) -> Result<Report, StorageError> {
        let mut report = Report::default();
        let here: BTreeMap<String, Version> = self.local.list("")?.into_iter().filter(|e| mirrored(&e.name)).map(|e| (e.name, e.version)).collect();
        for (name, version) in &here {
            if self.diverged.contains(name) || self.known.get(name).is_some_and(|k| k.local == *version) {
                continue;
            }
            let got = match self.local.get(name) {
                Ok(got) => got,
                Err(StorageError::NotFound(_)) => continue,
                Err(e) => {
                    report.failed.push((name.clone(), e.to_string()));
                    continue;
                }
            };
            let cond = self.known.get(name).map_or(Condition::IfAbsent, |k| Condition::IfVersion(k.remote.clone()));
            if !may() {
                return Ok(report);
            }
            match self.remote.put(name, &got.bytes, &cond) {
                Ok(remote) => {
                    self.known.insert(name.clone(), Known { local: got.version, remote });
                    report.uploaded.push(name.clone());
                }
                Err(StorageError::Conflict(_)) => {
                    self.diverged.insert(name.clone());
                    report.conflicts.push(name.clone());
                }
                Err(e) => report.failed.push((name.clone(), e.to_string())),
            }
        }
        let gone: Vec<String> = self.known.keys().filter(|n| !here.contains_key(*n)).cloned().collect();
        if here.is_empty() && !gone.is_empty() {
            // a folder that lost everything (a disk that was not restored) must not empty the storage
            report.notes.push("the folder is empty: nothing was removed from the storage".to_owned());
            return Ok(report);
        }
        for name in gone {
            let at = self.known.get(&name).map(|k| k.remote.clone());
            if !may() {
                break;
            }
            match self.remote.delete(&name, at.as_ref()) {
                Ok(()) | Err(StorageError::NotFound(_)) => {
                    self.known.remove(&name);
                    report.deleted.push(name);
                }
                Err(StorageError::Conflict(_)) => {
                    self.known.remove(&name);
                    report.conflicts.push(name);
                }
                Err(e) => report.failed.push((name, e.to_string())),
            }
        }
        if !(report.uploaded.is_empty() && report.deleted.is_empty() && report.conflicts.is_empty()) {
            self.save_state(&mut report);
        }
        Ok(report)
    }
}

/// What a state file holds for `destination`: nothing when it was written for another one.
fn parse_state(text: &str, destination: &str) -> BTreeMap<String, Known> {
    let mut lines = text.lines();
    if lines.next() != Some(destination) {
        return BTreeMap::new();
    }
    lines
        .filter_map(|line| {
            let mut parts = line.split('\t');
            Some((parts.next()?.to_owned(), Known { local: Version(parts.next()?.to_owned()), remote: Version(parts.next()?.to_owned()) }))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Memory;
    use std::fs;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU64, Ordering};

    static COUNT: AtomicU64 = AtomicU64::new(0);

    struct Dir(PathBuf);
    impl Dir {
        fn new() -> Self {
            let dir = std::env::temp_dir().join(format!("inkboard-mirror-{}-{}", std::process::id(), COUNT.fetch_add(1, Ordering::Relaxed)));
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
        fn write(&self, name: &str, text: &str) {
            let path = self.0.join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }
        fn read(&self, name: &str) -> Option<String> {
            fs::read_to_string(self.0.join(name)).ok()
        }
    }
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn setup() -> (Dir, Arc<Memory>, Mirror) {
        let (dir, remote) = (Dir::new(), Arc::new(Memory::new()));
        let mirror = Mirror::new(&dir.0, Box::new(remote.clone())).unwrap();
        (dir, remote, mirror)
    }

    fn remote_text(remote: &Memory, name: &str) -> Option<String> {
        remote.get(name).ok().map(|s| String::from_utf8(s.bytes).unwrap())
    }

    #[test]
    fn an_empty_folder_is_filled_from_the_storage_and_then_nothing_is_sent_back() {
        let (dir, remote, mut mirror) = setup();
        remote.put("Plan.inkboard", b"plan", &Condition::Any).unwrap();
        remote.put(".inkboard-server.json", b"{}", &Condition::Any).unwrap();
        remote.put("Plan.inkboard.serve", b"keys", &Condition::Any).unwrap();
        let report = mirror.pull().unwrap();
        assert_eq!(report.downloaded.len(), 3, "{report:?}");
        assert_eq!(dir.read("Plan.inkboard").as_deref(), Some("plan"));
        assert_eq!(dir.read("Plan.inkboard.serve").as_deref(), Some("keys"));
        assert!(mirror.push().unwrap().is_quiet(), "what was just downloaded is in step");
    }

    #[test]
    fn what_the_server_writes_is_copied_and_what_it_removes_is_removed() {
        let (dir, remote, mut mirror) = setup();
        dir.write("A.inkboard", "one");
        dir.write(".inkboard-server/removed/x.json", "kept");
        let report = mirror.push().unwrap();
        assert_eq!(report.uploaded.len(), 2, "{report:?}");
        assert_eq!(remote_text(&remote, "A.inkboard").as_deref(), Some("one"));
        assert_eq!(remote_text(&remote, ".inkboard-server/removed/x.json").as_deref(), Some("kept"));

        dir.write("A.inkboard", "three");
        dir.write("B.inkboard", "b");
        let report = mirror.push().unwrap();
        assert_eq!(report.uploaded, ["A.inkboard", "B.inkboard"]);
        assert_eq!(remote_text(&remote, "A.inkboard").as_deref(), Some("three"));
        assert!(mirror.push().unwrap().is_quiet(), "nothing changed: nothing is sent");

        fs::remove_file(dir.0.join("B.inkboard")).unwrap();
        let report = mirror.push().unwrap();
        assert_eq!(report.deleted, ["B.inkboard"]);
        assert_eq!(remote_text(&remote, "B.inkboard"), None);
    }

    #[test]
    fn the_leases_of_the_storage_are_never_brought_to_the_folder() {
        let (dir, remote, mut mirror) = setup();
        remote.put("leases/server", b"x", &Condition::Any).unwrap();
        remote.put("A.inkboard", b"a", &Condition::Any).unwrap();
        assert_eq!(mirror.pull().unwrap().downloaded, ["A.inkboard"]);
        assert!(dir.read("leases/server").is_none());
        dir.write("leases/mine", "y");
        assert!(mirror.push().unwrap().is_quiet(), "nor sent");
    }

    #[test]
    fn lock_and_probe_files_stay_local() {
        let (dir, remote, mut mirror) = setup();
        dir.write(".inkboard-server.lock", "");
        dir.write(".inkboard-server.1-2.probe", "");
        dir.write("A.inkboard.lock", "");
        dir.write("A.inkboard", "a");
        mirror.push().unwrap();
        let names: Vec<_> = remote.list("").unwrap().into_iter().map(|e| e.name).collect();
        assert_eq!(names, ["A.inkboard"]);
    }

    #[test]
    fn a_board_changed_by_someone_else_is_reported_and_left_alone_on_both_sides() {
        let (dir, remote, mut mirror) = setup();
        remote.put("A.inkboard", b"v1", &Condition::Any).unwrap();
        mirror.pull().unwrap();
        remote.put("A.inkboard", b"other writer", &Condition::Any).unwrap();
        dir.write("A.inkboard", "ours");
        let report = mirror.push().unwrap();
        assert_eq!(report.conflicts, ["A.inkboard"], "{report:?}");
        assert_eq!(remote_text(&remote, "A.inkboard").as_deref(), Some("other writer"), "the other writer's version is not overwritten");
        assert_eq!(dir.read("A.inkboard").as_deref(), Some("ours"));
        assert!(mirror.push().unwrap().is_quiet(), "said once, then left alone");
    }

    #[test]
    fn a_folder_that_differs_from_the_storage_at_the_start_is_not_overwritten() {
        let (dir, remote, mut mirror) = setup();
        remote.put("A.inkboard", b"remote", &Condition::Any).unwrap();
        dir.write("A.inkboard", "local");
        let report = mirror.pull().unwrap();
        assert_eq!(report.conflicts, ["A.inkboard"]);
        assert_eq!(dir.read("A.inkboard").as_deref(), Some("local"));
        assert!(mirror.push().unwrap().is_quiet());
        assert_eq!(remote_text(&remote, "A.inkboard").as_deref(), Some("remote"));
    }

    #[test]
    fn an_empty_folder_never_empties_the_storage() {
        let (dir, remote, mut mirror) = setup();
        dir.write("A.inkboard", "a");
        mirror.push().unwrap();
        fs::remove_file(dir.0.join("A.inkboard")).unwrap();
        let report = mirror.push().unwrap();
        assert_eq!(report.deleted.len(), 0, "{report:?}");
        assert_eq!(report.notes.len(), 1);
        assert_eq!(remote_text(&remote, "A.inkboard").as_deref(), Some("a"));
    }

    #[test]
    fn a_failed_copy_is_tried_again_by_the_next_pass() {
        let (dir, remote, mut mirror) = setup();
        dir.write("A.inkboard", "a");
        remote.fail_next(StorageError::Unavailable("down".into()));
        let report = mirror.push().unwrap();
        assert_eq!(report.failed.len(), 1, "{report:?}");
        assert_eq!(remote_text(&remote, "A.inkboard"), None);
        assert_eq!(mirror.push().unwrap().uploaded, ["A.inkboard"]);
        assert_eq!(remote_text(&remote, "A.inkboard").as_deref(), Some("a"));
    }

    #[test]
    fn once_writing_is_no_longer_allowed_nothing_more_is_written() {
        let (dir, remote, mut mirror) = setup();
        dir.write("A.inkboard", "a");
        dir.write("B.inkboard", "b");
        let asked = AtomicU64::new(0);
        let report = mirror.push_while(&|| asked.fetch_add(1, Ordering::Relaxed) == 0).unwrap();
        assert_eq!(report.uploaded, ["A.inkboard"]);
        assert_eq!(remote_text(&remote, "B.inkboard"), None);
        fs::remove_file(dir.0.join("A.inkboard")).unwrap();
        let report = mirror.push_while(&|| false).unwrap();
        assert_eq!(report, Report::default());
        assert_eq!(remote_text(&remote, "A.inkboard").as_deref(), Some("a"), "nor removed");
    }

    #[test]
    fn a_storage_that_cannot_be_listed_is_an_error_not_an_empty_one() {
        let (_dir, remote, mut mirror) = setup();
        remote.fail_next(StorageError::Unavailable("down".into()));
        assert!(mirror.pull().is_err());
    }
    /// A folder as it was left by a server that ran with the mirror, and a mirror on it that remembers.
    fn left_by_a_server() -> (Dir, Arc<Memory>) {
        let (dir, remote) = (Dir::new(), Arc::new(Memory::new()));
        let mut first = Mirror::new(&dir.0, Box::new(remote.clone())).unwrap().remembering("bucket/a");
        dir.write("A.inkboard", "one");
        assert_eq!(first.push().unwrap().uploaded.len(), 1);
        (dir, remote)
    }

    #[test]
    fn a_folder_that_did_not_change_takes_the_newer_copy_of_the_storage() {
        let (dir, remote) = left_by_a_server();
        remote.put("A.inkboard", b"two, from another server", &Condition::Any).unwrap();
        let mut again = Mirror::new(&dir.0, Box::new(remote.clone())).unwrap().remembering("bucket/a");
        let report = again.pull().unwrap();
        assert_eq!((report.downloaded.as_slice(), report.conflicts.is_empty()), (&["A.inkboard".to_owned()][..], true), "{report:?}");
        assert_eq!(dir.read("A.inkboard").as_deref(), Some("two, from another server"));
        assert!(again.push().unwrap().is_quiet(), "what was just taken is in step");
    }

    #[test]
    fn a_folder_that_changed_since_is_a_conflict_and_keeps_its_file() {
        let (dir, remote) = left_by_a_server();
        remote.put("A.inkboard", b"two, from another server", &Condition::Any).unwrap();
        dir.write("A.inkboard", "edited here, longer");
        let mut again = Mirror::new(&dir.0, Box::new(remote.clone())).unwrap().remembering("bucket/a");
        let report = again.pull().unwrap();
        assert_eq!(report.conflicts, ["A.inkboard"], "{report:?}");
        assert_eq!(dir.read("A.inkboard").as_deref(), Some("edited here, longer"));
    }

    #[test]
    fn what_was_seen_for_another_destination_is_not_trusted() {
        let (dir, remote) = left_by_a_server();
        remote.put("A.inkboard", b"two, from another server", &Condition::Any).unwrap();
        let mut again = Mirror::new(&dir.0, Box::new(remote.clone())).unwrap().remembering("bucket/other");
        assert_eq!(again.pull().unwrap().conflicts, ["A.inkboard"]);
        assert_eq!(dir.read("A.inkboard").as_deref(), Some("one"));
    }

    #[test]
    fn what_the_storage_lost_is_put_aside_and_never_deleted_and_never_sent_back() {
        let (dir, remote) = left_by_a_server();
        remote.put("B.inkboard", b"other", &Condition::Any).unwrap();
        remote.delete("A.inkboard", None).unwrap();
        let mut again = Mirror::new(&dir.0, Box::new(remote.clone())).unwrap().remembering("bucket/a");
        let report = again.pull().unwrap();
        assert_eq!(report.notes.len(), 1, "{report:?}");
        assert_eq!(dir.read("A.inkboard"), None);
        assert_eq!(dir.read(".mirror-aside/A.inkboard").as_deref(), Some("one"));
        assert!(again.push().unwrap().is_quiet());
        assert!(remote_text(&remote, "A.inkboard").is_none() && remote_text(&remote, ".mirror-aside/A.inkboard").is_none());
        assert!(remote_text(&remote, ".mirror-state").is_none(), "what the folder remembers stays in the folder");
    }

    #[test]
    fn an_empty_storage_moves_nothing_away() {
        let (dir, remote) = left_by_a_server();
        remote.delete("A.inkboard", None).unwrap();
        let mut again = Mirror::new(&dir.0, Box::new(remote.clone())).unwrap().remembering("bucket/a");
        assert_eq!(again.pull().unwrap().notes, Vec::<String>::new());
        assert_eq!(dir.read("A.inkboard").as_deref(), Some("one"));
    }
}
