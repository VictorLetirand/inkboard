//! A folder. Same rules as the folder server of today: only ordinary files are objects, symbolic links are never followed, and a
//! write goes to a temporary file that replaces the object (so a crash leaves the old one or the new one).

use crate::{Condition, Entry, Storage, StorageError, Stored, Version, check_name};
use std::fs::{self, Metadata};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::UNIX_EPOCH;

/// Deepest sub-folder listed.
const MAX_DEPTH: usize = 16;
static TMP_COUNT: AtomicU64 = AtomicU64::new(0);

/// Objects as files under a root folder. A version is the size and the modification time: two writes of the same size within the
/// clock's grain look the same. Conditions are checked under a lock of this value, not against other processes.
#[derive(Debug)]
pub struct LocalFolder {
    root: PathBuf,
    writing: Mutex<()>,
}

fn io_error(name: &str, e: &std::io::Error) -> StorageError {
    match e.kind() {
        ErrorKind::NotFound => StorageError::NotFound(name.to_owned()),
        ErrorKind::PermissionDenied => StorageError::Denied(name.to_owned()),
        _ => StorageError::Unavailable(format!("{name} ({e})")),
    }
}

/// A new file only its owner can read: what is stored may hold keys (the identity and the links of a server).
fn create_private(path: &Path) -> std::io::Result<fs::File> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(path)
}

/// Puts the finished temporary file in its place. When the object must not exist yet, a hard link makes it atomic even against another
/// process: it fails if the name is taken. Where links cannot be made, the plain replacement is used (the caller checked).
fn publish(tmp: &Path, path: &Path, must_be_new: bool) -> std::io::Result<()> {
    if must_be_new {
        match fs::hard_link(tmp, path) {
            Ok(()) => return fs::remove_file(tmp),
            Err(e) if e.kind() == ErrorKind::AlreadyExists => return Err(e),
            Err(_) => {}
        }
    }
    fs::rename(tmp, path)
}

/// A temporary file of a write in progress is not an object.
fn is_tmp(file_name: &str) -> bool {
    file_name.starts_with('.') && Path::new(file_name).extension().is_some_and(|e| e.eq_ignore_ascii_case("tmp"))
}

fn version_of(meta: &Metadata) -> Version {
    let nanos = meta.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_nanos());
    Version(format!("{}-{nanos}", meta.len()))
}

impl LocalFolder {
    /// `root` must be an existing folder.
    ///
    /// # Errors
    /// When `root` is not a folder.
    pub fn new(root: impl Into<PathBuf>) -> Result<Self, StorageError> {
        let root = root.into();
        match fs::metadata(&root) {
            Ok(m) if m.is_dir() => Ok(Self { root, writing: Mutex::new(()) }),
            Ok(_) => Err(StorageError::InvalidName(format!("{} is not a folder", root.display()))),
            Err(e) => Err(io_error(&root.display().to_string(), &e)),
        }
    }

    /// The file of an object. No part of the path that exists may be a link.
    fn path(&self, name: &str) -> Result<PathBuf, StorageError> {
        check_name(name)?;
        let mut path = self.root.clone();
        for part in name.split('/') {
            path.push(part);
            match fs::symlink_metadata(&path) {
                Ok(m) if m.file_type().is_symlink() => return Err(StorageError::Denied(format!("{name} (symbolic links are not followed)"))),
                Ok(_) => {}
                Err(e) if e.kind() == ErrorKind::NotFound => {}
                Err(e) => return Err(io_error(name, &e)),
            }
        }
        Ok(path)
    }

    /// The version of the ordinary file at `path`, if there is one.
    fn current(path: &Path, name: &str) -> Result<Option<Version>, StorageError> {
        match fs::symlink_metadata(path) {
            Ok(m) if m.is_file() => Ok(Some(version_of(&m))),
            Ok(_) => Err(StorageError::Denied(format!("{name} (not an ordinary file)"))),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
            Err(e) => Err(io_error(name, &e)),
        }
    }

    fn walk(dir: &Path, base: &str, depth: usize, prefix: &str, out: &mut Vec<Entry>) -> Result<(), StorageError> {
        let read = match fs::read_dir(dir) {
            Ok(r) => r,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(io_error(base, &e)),
        };
        for item in read {
            let item = item.map_err(|e| io_error(base, &e))?;
            let Some(file_name) = item.file_name().to_str().map(str::to_owned) else { continue };
            let name = if base.is_empty() { file_name.clone() } else { format!("{base}/{file_name}") };
            // a temporary file of a write in progress is not an object
            if is_tmp(&file_name) {
                continue;
            }
            let Ok(meta) = fs::symlink_metadata(item.path()) else { continue };
            if meta.is_dir() {
                // only the folders that can lead to the prefix
                if depth < MAX_DEPTH && (name.starts_with(prefix) || prefix.starts_with(&format!("{name}/"))) {
                    Self::walk(&item.path(), &name, depth + 1, prefix, out)?;
                }
            } else if meta.is_file() && name.starts_with(prefix) && check_name(&name).is_ok() {
                out.push(Entry { name, size: meta.len(), version: version_of(&meta) });
            }
        }
        Ok(())
    }
}

impl Storage for LocalFolder {
    fn list(&self, prefix: &str) -> Result<Vec<Entry>, StorageError> {
        let mut out = Vec::new();
        Self::walk(&self.root, "", 0, prefix, &mut out)?;
        out.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(out)
    }

    fn get(&self, name: &str) -> Result<Stored, StorageError> {
        let path = self.path(name)?;
        Self::current(&path, name)?.ok_or_else(|| StorageError::NotFound(name.to_owned()))?;
        let bytes = fs::read(&path).map_err(|e| io_error(name, &e))?;
        // the version of what was read: the file may have been replaced in between
        let version = Self::current(&path, name)?.ok_or_else(|| StorageError::NotFound(name.to_owned()))?;
        Ok(Stored { bytes, version })
    }

    fn put(&self, name: &str, bytes: &[u8], cond: &Condition) -> Result<Version, StorageError> {
        let path = self.path(name)?;
        let _writing = self.writing.lock().unwrap_or_else(PoisonError::into_inner);
        let there = Self::current(&path, name)?;
        let met = match cond {
            Condition::Any => true,
            Condition::IfAbsent => there.is_none(),
            Condition::IfVersion(v) => there.as_ref() == Some(v),
        };
        if !met {
            return Err(StorageError::Conflict(name.to_owned()));
        }
        let dir = path.parent().unwrap_or(&self.root);
        fs::create_dir_all(dir).map_err(|e| io_error(name, &e))?;
        let file_name = path.file_name().and_then(|n| n.to_str()).unwrap_or("object");
        let tmp = dir.join(format!(".{file_name}.{}-{}.tmp", std::process::id(), TMP_COUNT.fetch_add(1, Ordering::Relaxed)));
        let written = create_private(&tmp)
            .and_then(|mut f| f.write_all(bytes).and_then(|()| f.sync_all()))
            .and_then(|()| publish(&tmp, &path, matches!(cond, Condition::IfAbsent)));
        if let Err(e) = written {
            let _ = fs::remove_file(&tmp);
            return Err(if e.kind() == ErrorKind::AlreadyExists { StorageError::Conflict(name.to_owned()) } else { io_error(name, &e) });
        }
        Self::current(&path, name)?.ok_or_else(|| StorageError::Corrupt(name.to_owned()))
    }

    fn delete(&self, name: &str, if_version: Option<&Version>) -> Result<(), StorageError> {
        let path = self.path(name)?;
        let _writing = self.writing.lock().unwrap_or_else(PoisonError::into_inner);
        let there = Self::current(&path, name)?.ok_or_else(|| StorageError::NotFound(name.to_owned()))?;
        if if_version.is_some_and(|v| *v != there) {
            return Err(StorageError::Conflict(name.to_owned()));
        }
        fs::remove_file(&path).map_err(|e| io_error(name, &e))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::conformance;

    struct Dir(PathBuf);
    impl Dir {
        fn new(tag: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("inkboard-storage-{tag}-{}-{}", std::process::id(), TMP_COUNT.fetch_add(1, Ordering::Relaxed)));
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn keeps_the_rules_of_a_storage() {
        let dir = Dir::new("rules");
        conformance::run(&LocalFolder::new(&dir.0).unwrap());
        let left: Vec<_> =
            fs::read_dir(&dir.0).unwrap().filter_map(Result::ok).map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| is_tmp(n)).collect();
        assert_eq!(left.len(), 0, "temporary files left: {left:?}");
    }

    #[cfg(unix)]
    #[test]
    fn a_stored_file_can_only_be_read_by_its_owner() {
        use std::os::unix::fs::PermissionsExt;
        let dir = Dir::new("mode");
        LocalFolder::new(&dir.0).unwrap().put("keys", b"secret", &Condition::Any).unwrap();
        assert_eq!(fs::metadata(dir.0.join("keys")).unwrap().permissions().mode() & 0o077, 0);
    }

    #[test]
    fn objects_are_files_and_survive_a_new_instance() {
        let dir = Dir::new("files");
        LocalFolder::new(&dir.0).unwrap().put("Plan.inkboard", b"{}", &Condition::Any).unwrap();
        assert_eq!(fs::read(dir.0.join("Plan.inkboard")).unwrap(), b"{}");
        assert_eq!(LocalFolder::new(&dir.0).unwrap().get("Plan.inkboard").unwrap().bytes, b"{}");
        LocalFolder::new(&dir.0).unwrap().put("deep/er/x", b"1", &Condition::Any).unwrap();
        assert!(dir.0.join("deep").join("er").join("x").is_file(), "folders are made on the way");
    }

    #[test]
    fn a_root_that_is_not_a_folder_is_refused() {
        let dir = Dir::new("root");
        fs::write(dir.0.join("f"), b"x").unwrap();
        assert!(LocalFolder::new(dir.0.join("f")).is_err());
        assert!(LocalFolder::new(dir.0.join("missing")).is_err());
    }

    #[test]
    fn a_symbolic_link_is_never_followed() {
        let dir = Dir::new("links");
        let outside = Dir::new("outside");
        fs::write(outside.0.join("secret"), b"s").unwrap();
        let link = |from: &Path, to: &Path| {
            #[cfg(unix)]
            return std::os::unix::fs::symlink(to, from).is_ok();
            #[cfg(windows)]
            return std::os::windows::fs::symlink_file(to, from).is_ok();
            #[allow(unreachable_code)]
            false
        };
        if !link(&dir.0.join("l.inkboard"), &outside.0.join("secret")) {
            return; // links cannot be made here (Windows without the right)
        }
        let s = LocalFolder::new(&dir.0).unwrap();
        assert!(matches!(s.get("l.inkboard"), Err(StorageError::Denied(_))));
        assert!(matches!(s.put("l.inkboard", b"x", &Condition::Any), Err(StorageError::Denied(_))));
        assert_eq!(fs::read(outside.0.join("secret")).unwrap(), b"s", "nothing was written through the link");
        assert!(s.list("").unwrap().is_empty(), "a link is not an object");
    }
}
