//! A lease: the right to be the one server that works on a copy, held for a while and renewed, so that when the holder dies another
//! can take over once the time is up. It is an object (`name`) holding the owner and the time of day when the lease ends; every change
//! of it is conditional on the version seen, so that two servers cannot both believe they hold it.
//!
//! Clocks: the end of the lease is a time of day, written by the holder and read by the others. Machines whose clocks differ by more
//! than the margin ask of [`Lease::valid_at`] can both think they hold it: keep the clocks in step (NTP) and the lease long.

use crate::{Condition, Storage, StorageError, Version};
use std::sync::Arc;

const HEADER: &str = "inkboard-lease 1";

/// Who holds a lease that is not ours, and until when (time of day, seconds).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Held {
    pub owner: String,
    pub until: u64,
}

/// A lease we hold.
#[derive(Debug)]
pub struct Lease {
    storage: Arc<dyn Storage>,
    name: String,
    owner: String,
    ttl: u64,
    version: Version,
    expires: u64,
}

fn text(owner: &str, expires: u64) -> String {
    format!("{HEADER}\nowner: {owner}\nexpires: {expires}\n")
}

fn parse(bytes: &[u8], name: &str) -> Result<(String, u64), StorageError> {
    let corrupt = || StorageError::Corrupt(format!("{name} (not a lease)"));
    let text = std::str::from_utf8(bytes).map_err(|_| corrupt())?;
    let mut lines = text.lines();
    if lines.next() != Some(HEADER) {
        return Err(corrupt());
    }
    let owner = lines.next().and_then(|l| l.strip_prefix("owner: ")).ok_or_else(corrupt)?;
    let expires = lines.next().and_then(|l| l.strip_prefix("expires: ")).and_then(|v| v.parse().ok()).ok_or_else(corrupt)?;
    Ok((owner.to_owned(), expires))
}

impl Lease {
    /// Takes the lease `name` for `owner` when it is free, expired, or ours already.
    ///
    /// # Errors
    /// When the storage cannot be reached, or the object is not a lease (it is then left alone).
    #[allow(clippy::needless_pass_by_value, reason = "the lease keeps its own handle; callers hand one over")]
    pub fn acquire(storage: Arc<dyn Storage>, name: &str, owner: &str, ttl: u64, now: u64) -> Result<Result<Self, Held>, StorageError> {
        let expires = now.saturating_add(ttl);
        let body = text(owner, expires);
        let made = |version| Self { storage: storage.clone(), name: name.to_owned(), owner: owner.to_owned(), ttl, version, expires };
        let held_by = |storage: &dyn Storage| -> Result<Held, StorageError> {
            let (owner, until) = parse(&storage.get(name)?.bytes, name)?;
            Ok(Held { owner, until })
        };
        match storage.get(name) {
            Err(StorageError::NotFound(_)) => match storage.put(name, body.as_bytes(), &Condition::IfAbsent) {
                Ok(version) => Ok(Ok(made(version))),
                Err(StorageError::Conflict(_)) => Ok(Err(held_by(&*storage)?)),
                Err(e) => Err(e),
            },
            Err(e) => Err(e),
            Ok(stored) => {
                let (holder, until) = parse(&stored.bytes, name)?;
                if holder != owner && until > now {
                    return Ok(Err(Held { owner: holder, until }));
                }
                match storage.put(name, body.as_bytes(), &Condition::IfVersion(stored.version)) {
                    Ok(version) => Ok(Ok(made(version))),
                    Err(StorageError::Conflict(_)) => Ok(Err(held_by(&*storage)?)),
                    Err(e) => Err(e),
                }
            }
        }
    }

    /// Pushes the end of the lease `ttl` seconds after `now`.
    ///
    /// # Errors
    /// [`StorageError::Conflict`] when somebody else took the lease meanwhile: it is lost, stop working on the copy. Any other error
    /// is a failure to reach the storage: the lease is still ours until [`Lease::valid_at`] says no.
    pub fn renew(&mut self, now: u64) -> Result<(), StorageError> {
        let expires = now.saturating_add(self.ttl);
        self.version = self.storage.put(&self.name, text(&self.owner, expires).as_bytes(), &Condition::IfVersion(self.version.clone()))?;
        self.expires = expires;
        Ok(())
    }

    /// Whether the lease is still ours with `margin` seconds to spare. A holder that cannot renew must stop working when this is false:
    /// from then on another server may take over.
    #[must_use]
    pub fn valid_at(&self, now: u64, margin: u64) -> bool {
        now.saturating_add(margin) < self.expires
    }

    /// Time of day when the lease ends if it is not renewed.
    #[must_use]
    pub fn expires(&self) -> u64 {
        self.expires
    }

    /// Gives the lease back at once, so that another server need not wait for it to end. Does nothing if it was lost.
    ///
    /// # Errors
    /// When the storage cannot be reached (the lease then ends by itself).
    pub fn release(self) -> Result<(), StorageError> {
        match self.storage.delete(&self.name, Some(&self.version)) {
            Err(StorageError::Conflict(_) | StorageError::NotFound(_)) => Ok(()),
            other => other,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Memory;

    fn store() -> Arc<Memory> {
        Arc::new(Memory::new())
    }

    fn take(s: &Arc<Memory>, owner: &str, now: u64) -> Result<Lease, Held> {
        Lease::acquire(s.clone(), "leases/server", owner, 30, now).unwrap()
    }

    #[test]
    fn a_free_lease_is_taken_and_a_held_one_is_refused_with_its_holder() {
        let s = store();
        let a = take(&s, "a", 1_000).expect("free");
        assert_eq!(a.expires(), 1_030);
        assert_eq!(take(&s, "b", 1_010).unwrap_err(), Held { owner: "a".into(), until: 1_030 });
    }

    #[test]
    fn an_expired_lease_is_taken_over_and_the_old_holder_learns_it_on_renewing() {
        let s = store();
        let mut a = take(&s, "a", 1_000).unwrap();
        let mut b = take(&s, "b", 1_031).expect("expired");
        assert!(matches!(a.renew(1_032), Err(StorageError::Conflict(_))), "a lost it");
        b.renew(1_040).unwrap();
        assert_eq!(b.expires(), 1_070);
        assert_eq!(take(&s, "a", 1_050).unwrap_err().owner, "b");
    }

    #[test]
    fn renewing_keeps_the_lease() {
        let s = store();
        let mut a = take(&s, "a", 1_000).unwrap();
        a.renew(1_020).unwrap();
        assert_eq!(take(&s, "b", 1_040).unwrap_err().until, 1_050, "the end moved");
    }

    #[test]
    fn a_holder_stops_before_the_lease_ends() {
        let s = store();
        let a = take(&s, "a", 1_000).unwrap();
        assert!(a.valid_at(1_010, 10));
        assert!(!a.valid_at(1_020, 10), "ten seconds before the end is the end, with a margin of ten");
        assert!(!a.valid_at(1_030, 0));
    }

    #[test]
    fn a_released_lease_is_free_at_once_and_releasing_a_lost_one_changes_nothing() {
        let s = store();
        let a = take(&s, "a", 1_000).unwrap();
        a.release().unwrap();
        let b = take(&s, "b", 1_001).expect("free again");
        let old = take(&s, "c", 5_000).expect("b's has ended");
        b.release().unwrap();
        assert_eq!(take(&s, "d", 5_001).unwrap_err().owner, "c", "b's release did not remove c's lease");
        drop(old);
    }

    #[test]
    fn what_is_not_a_lease_is_an_error_and_is_left_alone() {
        let s = store();
        s.put("leases/server", b"something else", &Condition::Any).unwrap();
        assert!(matches!(Lease::acquire(s.clone(), "leases/server", "a", 30, 1).unwrap_err(), StorageError::Corrupt(_)));
        assert_eq!(s.get("leases/server").unwrap().bytes, b"something else");
    }

    #[test]
    fn a_failure_to_reach_the_storage_is_not_a_lost_lease() {
        let s = store();
        let mut a = take(&s, "a", 1_000).unwrap();
        s.fail_next(StorageError::Unavailable("down".into()));
        assert!(matches!(a.renew(1_010), Err(StorageError::Unavailable(_))));
        a.renew(1_011).unwrap();
    }
}
