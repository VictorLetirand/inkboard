//! Every board of a folder from one server, on the simulated network with a virtual clock: nothing leaves the machine and no test
//! measures a duration.

use inkboard_server::folder::{BadId, MAX_ID_CHARS, check_id, fold_id};
use inkboard_server::state::{BoardState, ServerState, State, beside};
use std::path::PathBuf;

/// A folder of its own for one test, removed at the end.
struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("inkboard-folder-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
    fn board(&self, id: &str) -> PathBuf {
        self.0.join(format!("{id}.inkboard"))
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The 64-digit values of a state file.
fn secrets(text: &str) -> Vec<&str> {
    text.split('"').filter(|part| part.len() == 64).collect()
}

#[test]
fn names_with_spaces_and_accents_are_identifiers() {
    for id in ["plan", "Mon schéma", "Plan (v2)", "été 2026", "a..b", "CONSOLE", "com10", "Mon CON", "日本", &"é".repeat(MAX_ID_CHARS)] {
        assert_eq!(check_id(id), Ok(()), "{id:?}");
    }
}

#[test]
fn hostile_names_are_not_identifiers() {
    for (id, why) in [
        ("", BadId::Empty),
        (&"a".repeat(MAX_ID_CHARS + 1), BadId::TooLong),
        (".cache", BadId::Edge),
        ("..", BadId::Edge),
        ("plan.", BadId::Edge),
        ("plan ", BadId::Edge),
        (" plan", BadId::Edge),
        ("a/b", BadId::Character),
        ("a\\b", BadId::Character),
        ("../up", BadId::Character),
        ("a:b", BadId::Character),
        ("a*b", BadId::Character),
        ("a?b", BadId::Character),
        ("a\"b", BadId::Character),
        ("a<b", BadId::Character),
        ("a>b", BadId::Character),
        ("a|b", BadId::Character),
        ("a\nb", BadId::Character),
        ("a\tb", BadId::Character),
        ("a\u{7}b", BadId::Character),
        ("pl\u{200B}an", BadId::Character),
        ("pl\u{202E}an", BadId::Character),
        ("pl\u{3164}an", BadId::Character),
        ("pl\u{2028}an", BadId::Character),
        ("pl\u{A0}an", BadId::Character),
        ("CON", BadId::Reserved),
        ("nul", BadId::Reserved),
        ("Com1", BadId::Reserved),
        ("LPT9", BadId::Reserved),
        ("COM¹", BadId::Reserved),
        ("aux.old", BadId::Reserved),
        ("prn .x", BadId::Reserved),
    ] {
        assert_eq!(check_id(id), Err(why), "{id:?}");
    }
}

#[test]
fn identifiers_that_differ_by_case_only_are_the_same() {
    assert_eq!(fold_id("Mon Schéma"), fold_id("mon SCHÉMA"));
    assert_ne!(fold_id("plan"), fold_id("plans"));
}

#[test]
fn a_board_of_a_folder_keeps_two_keys_and_a_count_and_never_shows_them() {
    let dir = Folder::new("board-state");
    let path = beside(&dir.board("plan"), ".serve");
    assert_eq!(BoardState::load(&path).unwrap(), None);
    let mut state = BoardState::fresh().unwrap();
    let first = state.next_start().unwrap();
    assert!(state.next_start().unwrap() > first);
    state.save(&path).unwrap();
    assert_eq!(BoardState::load(&path).unwrap(), Some(state.clone()));
    let stored = std::fs::read_to_string(&path).unwrap();
    assert!(stored.contains("\"version\": 2") && !stored.contains("identity") && !stored.contains("relay"), "{stored}");
    let secrets = secrets(&stored);
    assert_eq!(secrets.len(), 2);
    let shown = format!("{state:?}");
    assert!(secrets.iter().all(|s| !shown.contains(s)) && !shown.contains("keys"), "{shown}");
    #[cfg(unix)]
    assert_eq!(std::os::unix::fs::PermissionsExt::mode(&std::fs::metadata(&path).unwrap().permissions()) & 0o777, 0o600);

    let same_twice = stored.replace(secrets[1], secrets[0]);
    for damaged in ["", "{", "{\"version\": 2}", &stored.replace("\"version\": 2", "\"version\": 3"), &stored.replace(secrets[0], "zz"), &same_twice] {
        std::fs::write(&path, damaged).unwrap();
        let error = format!("{:#}", BoardState::load(&path).unwrap_err());
        assert!(secrets.iter().all(|s| !error.contains(s)), "{error}");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), damaged, "left as it was");
    }
}

#[test]
fn neither_mode_takes_over_the_state_of_the_other() {
    let dir = Folder::new("versions");
    let path = beside(&dir.board("plan"), ".serve");

    State::fresh().unwrap().save(&path).unwrap();
    let alone = std::fs::read_to_string(&path).unwrap();
    let error = format!("{:#}", BoardState::load(&path).unwrap_err());
    assert!(error.contains("serve <file>") && error.contains("delete it"), "{error}");
    assert!(secrets(&alone).iter().all(|s| !error.contains(s)), "{error}");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), alone, "left as it was");

    BoardState::fresh().unwrap().save(&path).unwrap();
    let folded = std::fs::read_to_string(&path).unwrap();
    let error = format!("{:#}", State::load_or_fresh(&path).unwrap_err());
    assert!(error.contains("served folder"), "{error}");
    assert!(secrets(&folded).iter().all(|s| !error.contains(s)), "{error}");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), folded, "left as it was");
}

#[test]
fn the_identity_of_a_folder_is_kept_never_shown_and_never_replaced_when_damaged() {
    let dir = Folder::new("server-state");
    let path = dir.0.join("server.json");
    let mut state = ServerState::load_or_fresh(&path).unwrap();
    assert!(!path.exists(), "reading creates nothing");
    state.relay = Some("https://relay.example/".to_owned());
    state.starts = 3;
    state.save(&path).unwrap();
    assert_eq!(ServerState::load_or_fresh(&path).unwrap(), state);
    let stored = std::fs::read_to_string(&path).unwrap();
    let secret = secrets(&stored)[0];
    let shown = format!("{state:?}");
    assert!(!shown.contains(secret) && !shown.contains("identity"), "{shown}");
    #[cfg(unix)]
    assert_eq!(std::os::unix::fs::PermissionsExt::mode(&std::fs::metadata(&path).unwrap().permissions()) & 0o777, 0o600);

    for damaged in ["", "{", "{\"version\": 1}", &stored.replace("\"version\": 1", "\"version\": 9"), &stored.replace(secret, "zz")] {
        std::fs::write(&path, damaged).unwrap();
        let error = format!("{:#}", ServerState::load_or_fresh(&path).unwrap_err());
        assert!(!error.contains(secret), "{error}");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), damaged, "left as it was");
    }
}
