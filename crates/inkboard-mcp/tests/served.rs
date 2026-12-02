//! File mode beside a server: it never writes a board somebody serves, nor reads or writes the server's own files. The locks are
//! taken here as `inkboard-server` takes them; no live server is reached.

#![allow(clippy::needless_pass_by_value, reason = "the arguments of a call are written where it is made")]

use inkboard_core::model::Document;
use inkboard_core::serial;
use inkboard_mcp::{Server, tools};
use serde_json::{Value, json};
use std::fs::{File, OpenOptions};
use std::path::{Path, PathBuf};

const SECRET: &str = "5ec2e75ec2e75ec2e75ec2e75ec2e7";

struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("inkboard-mcp-served-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let dir = Self(dir);
        serial::save(&Document::new("plan"), &dir.at("plan.inkboard")).unwrap();
        dir
    }
    fn at(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
    fn server(&self) -> Server {
        Server { root: Some(self.0.clone()), no_live: true, ..Default::default() }
    }
    fn call(&self, tool: &str, args: Value) -> Result<String, String> {
        tools::call(&self.server(), tool, &args)
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A lock held as a server holds it.
fn held(path: &Path) -> File {
    let file = OpenOptions::new().create(true).truncate(false).write(true).open(path).unwrap();
    file.try_lock().unwrap();
    file
}

/// Every call that would write `plan.inkboard`.
fn writing() -> Vec<(&'static str, Value)> {
    let plan = "plan.inkboard";
    vec![
        ("add_shape", json!({"path": plan, "geom": "rect"})),
        ("add_page", json!({"path": plan})),
        ("manage_pages", json!({"path": plan, "action": "list"})),
        ("batch", json!({"path": plan, "operations": [{"tool": "add_shape", "args": {"geom": "rect"}}]})),
        ("create_board", json!({"path": plan, "overwrite": true})),
        ("export", json!({"path": plan, "output": plan})),
        ("export", json!({"path": "free/other.inkboard", "output": plan})),
        ("render", json!({"path": "free/other.inkboard", "output": "picture.png"})),
    ]
}

fn assert_all_refused(dir: &Dir, calls: Vec<(&str, Value)>) {
    let before = std::fs::read(dir.at("plan.inkboard")).unwrap();
    for (tool, args) in calls {
        let error = dir.call(tool, args.clone()).expect_err(&format!("{tool} {args}"));
        assert!(error.contains("--live-file"), "{tool} {args}: {error}");
        assert_eq!(std::fs::read(dir.at("plan.inkboard")).unwrap(), before, "{tool} {args}");
    }
}

fn with_free_board(name: &str) -> Dir {
    let dir = Dir::new(name);
    std::fs::create_dir(dir.at("free")).unwrap();
    serial::save(&Document::new("other"), &dir.at("free/other.inkboard")).unwrap();
    dir.call("add_shape", json!({"path": "free/other.inkboard", "geom": "rect"})).unwrap();
    dir
}

#[test]
fn a_board_whose_lock_is_held_is_not_written() {
    let dir = with_free_board("board");
    let lock = held(&dir.at("plan.inkboard.lock"));
    let mut calls = writing();
    // the picture is not on the served board here: only its own folder matters
    calls.pop();
    assert_all_refused(&dir, calls);
    let seen: Value = serde_json::from_str(&dir.call("describe_board", json!({"path": "plan.inkboard"})).unwrap()).unwrap();
    assert!(seen["untrusted_text"].as_str().is_some_and(|t| t.contains("untrusted")), "{seen}");
    // a server that stopped leaves its lock file behind: it holds nothing
    drop(lock);
    dir.call("add_shape", json!({"path": "plan.inkboard", "geom": "rect"})).unwrap();
    assert!(!dir.call("describe_board", json!({"path": "plan.inkboard"})).unwrap().contains("untrusted_text"));
}

#[test]
fn nothing_is_written_in_a_served_folder_but_a_new_board() {
    let dir = with_free_board("folder");
    let _lock = held(&dir.at(".inkboard-server.lock"));
    assert_all_refused(&dir, writing());
    assert!(!dir.at("picture.png").exists());
    let seen = dir.call("describe_board", json!({"path": "plan.inkboard"})).unwrap();
    assert!(seen.contains("untrusted_text"), "{seen}");

    dir.call("create_board", json!({"path": "new.inkboard", "name": "New"})).unwrap();
    assert!(serial::load(&dir.at("new.inkboard")).is_ok());
    for args in [json!({"path": "new.inkboard"}), json!({"path": "newer.inkboard", "overwrite": true}), json!({"path": "old.inkboard.json"})] {
        assert!(dir.call("create_board", args.clone()).is_err(), "{args}");
    }
    assert!(!dir.at("newer.inkboard").exists() && !dir.at("old.inkboard.json").exists());
    // a board of that name was removed: its links are not ended yet, and would open the new one
    for suffix in [".serve", ".links"] {
        let name = format!("gone{}.inkboard", &suffix[1..]);
        std::fs::write(dir.at(&format!("{name}{suffix}")), SECRET).unwrap();
        assert!(dir.call("create_board", json!({"path": name})).is_err(), "{suffix}");
        assert!(!dir.at(&name).exists());
    }
}

#[test]
fn a_server_that_cannot_be_reached_is_not_replaced_by_the_file() {
    let dir = Dir::new("unreached");
    let _lock = held(&dir.at("plan.inkboard.lock"));
    // a discovery file whose port nobody listens on
    let port = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap().local_addr().unwrap().port();
    std::fs::write(dir.at("x.live.json"), json!({"port": port, "token": "t"}).to_string()).unwrap();
    let server = Server { root: Some(dir.0.clone()), live_file: Some(dir.at("x.live.json")), ..Default::default() };
    let before = std::fs::read(dir.at("plan.inkboard")).unwrap();
    let error = tools::call(&server, "add_shape", &json!({"path": "plan.inkboard", "geom": "rect"})).unwrap_err();
    assert!(error.contains("--live-file"), "{error}");
    assert_eq!(std::fs::read(dir.at("plan.inkboard")).unwrap(), before);
}

#[test]
fn the_files_of_a_server_are_never_read_or_written() {
    let dir = Dir::new("reserved");
    std::fs::create_dir_all(dir.at(".inkboard-server/restore/b-1")).unwrap();
    serial::save(&Document::new("point"), &dir.at(".inkboard-server/restore/b-1/auto-000000000001-000.inkboard.json")).unwrap();
    let mut names = vec![
        ".inkboard-server.json",
        ".inkboard-server.live.json",
        ".inkboard-server.lock",
        "plan.inkboard.serve",
        "plan.inkboard.links",
        "PLAN.INKBOARD.LINKS",
        "plan.inkboard.lock",
        "plan.inkboard.live.json",
        "plan.inkboard.links.tmp",
        "x.live.json",
        ".inkboard-server/restore/b-1/auto-000000000001-000.inkboard.json",
    ];
    // what Windows takes for the same file
    if cfg!(windows) {
        names.extend(["plan.inkboard.links.", "plan.inkboard.links ", "plan.inkboard.links::$DATA"]);
    }
    for name in &names {
        let file = dir.at(name.trim_end_matches(['.', ' ']).trim_end_matches("::$DATA"));
        if !file.exists() {
            std::fs::write(&file, format!("flowchart LR\n  A[{SECRET}] --> B")).unwrap();
        }
    }
    let before: Vec<Vec<u8>> = names.iter().take(11).map(|n| std::fs::read(dir.at(n)).unwrap()).collect();
    for name in &names {
        for (tool, args) in [
            ("describe_board", json!({"path": name})),
            ("add_shape", json!({"path": name, "geom": "rect"})),
            ("create_board", json!({"path": name, "overwrite": true})),
            ("export", json!({"path": "plan.inkboard", "output": name})),
            ("add_image", json!({"path": "plan.inkboard", "source": name})),
        ] {
            let error = dir.call(tool, args).expect_err(&format!("{tool} {name}"));
            assert!(error.contains("reserved") && !error.contains(SECRET), "{tool} {name}: {error}");
        }
    }
    let after: Vec<Vec<u8>> = names.iter().take(11).map(|n| std::fs::read(dir.at(n)).unwrap()).collect();
    assert_eq!(before, after);
    // no folder is made on the way to a refusal
    assert!(dir.call("export", json!({"path": "plan.inkboard", "output": ".inkboard-server/new/a.svg"})).is_err());
    assert!(!dir.at(".inkboard-server/new").exists());
    // and the restore points are not offered as boards
    let listed = Value::Array(dir.server().list_resources()).to_string();
    assert!(listed.contains("plan.inkboard") && !listed.contains("auto-000000000001"), "{listed}");
}

#[cfg(unix)]
#[test]
fn a_link_to_a_file_of_a_server_is_refused() {
    let dir = Dir::new("link");
    std::fs::write(dir.at("plan.inkboard.links"), SECRET).unwrap();
    std::os::unix::fs::symlink(dir.at("plan.inkboard.links"), dir.at("innocent.inkboard")).unwrap();
    let error = dir.call("describe_board", json!({"path": "innocent.inkboard"})).unwrap_err();
    assert!(error.contains("reserved") && !error.contains(SECRET), "{error}");
}

#[test]
fn nothing_leaves_a_served_board_for_a_file_and_no_file_enters_it() {
    let dir = Dir::new("files");
    let _lock = held(&dir.at("plan.inkboard.lock"));
    for (tool, args) in [
        ("export", json!({"path": "plan.inkboard", "output": "out/board.svg"})),
        ("render", json!({"path": "plan.inkboard", "output": "out/board.png"})),
        // the picture does not exist: the refusal comes before anything is read
        ("add_image", json!({"path": "plan.inkboard", "source": "nowhere.png"})),
    ] {
        let error = dir.call(tool, args.clone()).expect_err(&format!("{tool} {args}"));
        assert!(error.starts_with("Refused: on a server"), "{tool} {args}: {error}");
    }
    assert!(!dir.at("out").exists(), "no folder is made on the way to a refusal");
    // looking at it stays possible
    dir.call("describe_board", json!({"path": "plan.inkboard"})).unwrap();
}

#[test]
fn the_copy_a_server_saves_beside_a_changed_board_is_not_written_either() {
    let dir = Dir::new("conflict");
    serial::save(&Document::new("plan"), &dir.at("plan.conflict-1795803967.inkboard")).unwrap();
    let before = std::fs::read(dir.at("plan.conflict-1795803967.inkboard")).unwrap();
    let _lock = held(&dir.at("plan.inkboard.lock"));
    let error = dir.call("add_shape", json!({"path": "plan.conflict-1795803967.inkboard", "geom": "rect"})).unwrap_err();
    assert!(error.contains("--live-file"), "{error}");
    assert_eq!(std::fs::read(dir.at("plan.conflict-1795803967.inkboard")).unwrap(), before);
}
