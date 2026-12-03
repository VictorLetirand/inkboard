//! Objects in memory, for tests. Failures can be queued with [`Memory::fail_next`].

use crate::{Condition, Entry, Storage, StorageError, Stored, Version, check_name};
use std::collections::{BTreeMap, VecDeque};
use std::sync::{Mutex, MutexGuard, PoisonError};

#[derive(Debug, Default)]
struct Inner {
    objects: BTreeMap<String, (Vec<u8>, u64)>,
    counter: u64,
    faults: VecDeque<StorageError>,
}

/// An in-memory storage.
#[derive(Debug, Default)]
pub struct Memory(Mutex<Inner>);

impl Memory {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The next call (of any kind) fails with `error`, before doing anything.
    pub fn fail_next(&self, error: StorageError) {
        self.lock().faults.push_back(error);
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Locks, and raises the next queued failure.
    fn enter(&self) -> Result<MutexGuard<'_, Inner>, StorageError> {
        let mut inner = self.lock();
        match inner.faults.pop_front() {
            Some(e) => Err(e),
            None => Ok(inner),
        }
    }
}

fn version(n: u64) -> Version {
    Version(format!("v{n}"))
}

impl Storage for Memory {
    fn list(&self, prefix: &str) -> Result<Vec<Entry>, StorageError> {
        let inner = self.enter()?;
        Ok(inner
            .objects
            .range(prefix.to_owned()..)
            .take_while(|(name, _)| name.starts_with(prefix))
            .map(|(name, (bytes, n))| Entry { name: name.clone(), size: bytes.len() as u64, version: version(*n) })
            .collect())
    }

    fn get(&self, name: &str) -> Result<Stored, StorageError> {
        check_name(name)?;
        let inner = self.enter()?;
        inner.objects.get(name).map(|(bytes, n)| Stored { bytes: bytes.clone(), version: version(*n) }).ok_or_else(|| StorageError::NotFound(name.to_owned()))
    }

    fn put(&self, name: &str, bytes: &[u8], cond: &Condition) -> Result<Version, StorageError> {
        check_name(name)?;
        let mut inner = self.enter()?;
        let there = inner.objects.get(name).map(|(_, n)| version(*n));
        let met = match cond {
            Condition::Any => true,
            Condition::IfAbsent => there.is_none(),
            Condition::IfVersion(v) => there.as_ref() == Some(v),
        };
        if !met {
            return Err(StorageError::Conflict(name.to_owned()));
        }
        inner.counter += 1;
        let n = inner.counter;
        inner.objects.insert(name.to_owned(), (bytes.to_vec(), n));
        Ok(version(n))
    }

    fn delete(&self, name: &str, if_version: Option<&Version>) -> Result<(), StorageError> {
        check_name(name)?;
        let mut inner = self.enter()?;
        let there = inner.objects.get(name).map(|(_, n)| version(*n)).ok_or_else(|| StorageError::NotFound(name.to_owned()))?;
        if if_version.is_some_and(|v| *v != there) {
            return Err(StorageError::Conflict(name.to_owned()));
        }
        inner.objects.remove(name);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::conformance;

    #[test]
    fn keeps_the_rules_of_a_storage() {
        conformance::run(&Memory::new());
    }

    #[test]
    fn a_queued_failure_hits_the_next_call_only() {
        let m = Memory::new();
        m.fail_next(StorageError::Unavailable("down".into()));
        assert_eq!(m.put("a", b"x", &Condition::Any), Err(StorageError::Unavailable("down".into())));
        assert!(m.get("a").is_err(), "the failed put wrote nothing");
        m.put("a", b"x", &Condition::Any).unwrap();
        assert_eq!(m.get("a").unwrap().bytes, b"x");
    }
}
