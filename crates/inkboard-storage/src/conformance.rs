//! The behaviour every [`Storage`] must have. Each storage runs [`run`] in its tests, so that they cannot drift apart.

use crate::{Condition, MAX_NAME_LEN, Storage, StorageError, Version};

fn is<T: std::fmt::Debug>(r: Result<T, StorageError>, want: fn(&StorageError) -> bool, what: &str) {
    match r {
        Err(e) if want(&e) => {}
        other => panic!("{what}: unexpected {other:?}"),
    }
}

/// Runs every check on `s`, which must be empty.
///
/// # Panics
/// With the name of the first rule that is not kept.
pub fn run(s: &dyn Storage) {
    round_trip_and_versions(s);
    conditions(s);
    missing_objects(s);
    listing(s);
    copying(s);
    names(s);
}

fn round_trip_and_versions(s: &dyn Storage) {
    let v1 = s.put("a.inkboard", b"one", &Condition::Any).expect("put");
    let got = s.get("a.inkboard").expect("get");
    assert_eq!((got.bytes.as_slice(), &got.version), (&b"one"[..], &v1), "what was written is read back, at the version put returned");
    let v2 = s.put("a.inkboard", b"three", &Condition::Any).expect("overwrite");
    assert_ne!(v1, v2, "a new content is a new version");
    assert_eq!(s.get("a.inkboard").expect("get").bytes, b"three");
    s.put("empty", b"", &Condition::Any).expect("an empty object is an object");
    assert_eq!(s.get("empty").expect("get").bytes.len(), 0);
}

fn conditions(s: &dyn Storage) {
    let first = s.put("c", b"first", &Condition::IfAbsent).expect("created when there is nothing yet");
    is(s.put("c", b"other", &Condition::IfAbsent), |e| matches!(e, StorageError::Conflict(_)), "IfAbsent on an existing object");
    assert_eq!(s.get("c").expect("get").bytes, b"first", "a refused write changes nothing");
    let stale = Version("not-a-version".to_owned());
    is(s.put("c", b"x", &Condition::IfVersion(stale.clone())), |e| matches!(e, StorageError::Conflict(_)), "a stale version");
    is(s.put("nothing-here", b"x", &Condition::IfVersion(first.clone())), |e| matches!(e, StorageError::Conflict(_)), "IfVersion on a missing object");
    let next = s.put("c", b"second!", &Condition::IfVersion(first.clone())).expect("the current version is accepted");
    is(s.put("c", b"third", &Condition::IfVersion(first.clone())), |e| matches!(e, StorageError::Conflict(_)), "the version that was replaced");
    is(s.delete("c", Some(&first)), |e| matches!(e, StorageError::Conflict(_)), "delete at a stale version");
    assert_eq!(s.get("c").expect("still there").bytes, b"second!");
    s.delete("c", Some(&next)).expect("delete at the current version");
    is(s.get("c"), |e| matches!(e, StorageError::NotFound(_)), "get after delete");
}

fn missing_objects(s: &dyn Storage) {
    is(s.get("no/such"), |e| matches!(e, StorageError::NotFound(_)), "get");
    is(s.delete("no/such", None), |e| matches!(e, StorageError::NotFound(_)), "delete");
    is(s.copy("no/such", "x"), |e| matches!(e, StorageError::NotFound(_)), "copy");
}

fn listing(s: &dyn Storage) {
    for (name, bytes) in [("l/b.inkboard", &b"22"[..]), ("l/a.inkboard", b"1"), ("l/sub/c.inkboard.serve", b"333"), ("lx", b"4444"), ("m/z", b"5")] {
        s.put(name, bytes, &Condition::Any).expect("put");
    }
    let names = |prefix: &str| s.list(prefix).expect("list").into_iter().map(|e| e.name).collect::<Vec<_>>();
    assert_eq!(names("l/"), ["l/a.inkboard", "l/b.inkboard", "l/sub/c.inkboard.serve"], "by name, nested names included");
    assert_eq!(names("l"), ["l/a.inkboard", "l/b.inkboard", "l/sub/c.inkboard.serve", "lx"], "a prefix is a prefix of names, not a folder");
    assert_eq!(names("nothing"), Vec::<String>::new());
    let all = s.list("").expect("list");
    assert!(all.iter().any(|e| e.name == "m/z" && e.size == 1), "sizes are the lengths");
    assert!(all.windows(2).all(|w| w[0].name < w[1].name), "sorted");
    assert!(all.iter().all(|e| !e.name.contains(".tmp")), "no temporary file is listed");
    for e in &all {
        assert_eq!(s.get(&e.name).expect("get").version, e.version, "a listing gives the versions get gives");
    }
}

fn copying(s: &dyn Storage) {
    s.put("src", b"data", &Condition::Any).expect("put");
    s.put("dst", b"old", &Condition::Any).expect("put");
    let v = s.copy("src", "dst").expect("copy");
    assert_eq!(s.get("dst").expect("get").bytes, b"data");
    assert_eq!(s.get("dst").expect("get").version, v);
    assert_eq!(s.get("src").expect("get").bytes, b"data", "the source stays");
}

fn names(s: &dyn Storage) {
    let long = "x".repeat(MAX_NAME_LEN + 1);
    for bad in ["", "/a", "a/", "a//b", ".", "..", "a/../b", "a\\b", "c:x", "a*b", "a?b", "a b ", "a.", "tab\t", long.as_str()] {
        let invalid = |e: &StorageError| matches!(e, StorageError::InvalidName(_));
        is(s.get(bad), invalid, &format!("get {bad:?}"));
        is(s.put(bad, b"x", &Condition::Any), invalid, &format!("put {bad:?}"));
        is(s.delete(bad, None), invalid, &format!("delete {bad:?}"));
    }
    assert!(s.list("").expect("list").iter().all(|e| !e.name.is_empty()));
}
