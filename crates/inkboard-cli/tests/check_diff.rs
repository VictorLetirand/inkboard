//! `ink check` and `ink diff`: exit codes, output, hostile files, and no file written.

use inkboard_core::{Align, BoxGeom, Document, Frame, Label, Object, Style};
use std::path::PathBuf;
use std::process::{Command, Output};

fn dir() -> PathBuf {
    let dir = std::env::temp_dir().join(format!("ink-cli-check-diff-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn ink(args: &[&PathBuf], first: &str) -> Output {
    Command::new(env!("CARGO_BIN_EXE_ink")).arg(first).args(args).output().unwrap()
}

fn shape(x: f64, y: f64, text: &str) -> Object {
    Object::new_box(BoxGeom::Rect, Frame::new(x, y, 160.0, 80.0), Style::default(), Label::new(text, 18.0, Align::Center))
}

fn save(name: &str, doc: &Document) -> PathBuf {
    let path = dir().join(name);
    inkboard_core::serial::save(doc, &path).unwrap();
    path
}

fn clean_board() -> Document {
    let mut d = Document::new("Clean");
    d.pages[0].objects = vec![shape(0.0, 0.0, "A"), shape(260.0, 0.0, "B"), shape(0.0, 160.0, "C"), shape(260.0, 160.0, "D")];
    d
}

fn overlapping_board() -> Document {
    let mut d = Document::new("Overlap");
    d.pages[0].objects = vec![shape(0.0, 0.0, "A"), shape(60.0, 20.0, "B")];
    d
}

fn code(o: &Output) -> i32 {
    o.status.code().expect("the process ended normally")
}

fn text(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).into_owned()
}

#[test]
fn check_exits_0_on_a_clean_board_and_1_when_there_are_problems() {
    let clean = ink(&[&save("clean.inkboard", &clean_board())], "check");
    assert_eq!(code(&clean), 0, "{} {}", text(&clean), String::from_utf8_lossy(&clean.stderr));
    assert!(text(&clean).contains("no layout problem"), "{}", text(&clean));
    let bad = ink(&[&save("overlap.inkboard", &overlapping_board())], "check");
    assert_eq!(code(&bad), 1);
    let out = text(&bad);
    assert!(out.contains("issue(s)") && out.contains("overlap"), "{out}");
}

#[test]
fn check_json_is_readable_by_a_program() {
    let path = save("overlap-json.inkboard", &overlapping_board());
    let out = Command::new(env!("CARGO_BIN_EXE_ink")).arg("check").arg(&path).arg("--json").output().unwrap();
    assert_eq!(code(&out), 1);
    let json = text(&out);
    for part in ["\"ok\": false", "\"pages\"", "\"issues\"", "\"kind\": \"overlap\"", "\"severity\"", "\"ids\""] {
        assert!(json.contains(part), "{part} missing from {json}");
    }
    let ok = Command::new(env!("CARGO_BIN_EXE_ink")).arg("check").arg(save("clean-json.inkboard", &clean_board())).arg("--json").output().unwrap();
    assert_eq!(code(&ok), 0);
    assert!(text(&ok).contains("\"ok\": true"));
}

#[test]
fn diff_exits_0_when_identical_1_when_different_and_says_what() {
    let base = clean_board();
    let a = save("a.inkboard", &base);
    let same = ink(&[&a, &a], "diff");
    assert_eq!(code(&same), 0);
    assert_eq!(text(&same).trim(), "identical");
    let mut changed = base.clone();
    changed.pages[0].objects.remove(1);
    changed.pages[0].objects.push(shape(800.0, 0.0, "C"));
    if let inkboard_core::Kind::Box(b) = &mut changed.pages[0].objects[0].kind {
        b.label.text = inkboard_core::RichText::plain("A2");
        b.frame.x = 20.0;
    }
    let b = save("b.inkboard", &changed);
    let out = ink(&[&a, &b], "diff");
    assert_eq!(code(&out), 1);
    let report = text(&out);
    assert!(report.starts_with("pages: +0 -0 ~0; objects: +1 -1 ~1"), "{report}");
    assert!(report.contains("[text \"A\" -> \"A2\"]") && report.contains("position"), "{report}");
    let json = Command::new(env!("CARGO_BIN_EXE_ink")).arg("diff").arg(&a).arg(&b).arg("--json").output().unwrap();
    assert_eq!(code(&json), 1);
    for part in ["\"identical\": false", "\"added\"", "\"removed\"", "\"modified\"", "\"aspects\""] {
        assert!(text(&json).contains(part), "{part}");
    }
}

#[test]
fn hostile_missing_corrupt_and_too_recent_files_give_exit_2_and_a_message() {
    let good = save("good.inkboard", &clean_board());
    let garbage = dir().join("garbage.inkboard");
    std::fs::write(&garbage, "{ this is not a board").unwrap();
    let recent = dir().join("recent.inkboard");
    std::fs::write(&recent, r#"{"format":"inkboard","version":99,"document":{"name":"x","pages":[]}}"#).unwrap();
    let deep = dir().join("deep.inkboard");
    std::fs::write(&deep, format!("{}{}", "[".repeat(100_000), "]".repeat(100_000))).unwrap();
    let missing = dir().join("does-not-exist.inkboard");
    let folder = dir();
    for bad in [&garbage, &recent, &deep, &missing, &folder] {
        for out in [ink(&[bad], "check"), ink(&[&good, bad], "diff"), ink(&[bad, &good], "diff")] {
            assert_eq!(code(&out), 2, "{}: {}", bad.display(), String::from_utf8_lossy(&out.stderr));
            let message = String::from_utf8_lossy(&out.stderr);
            assert!(message.starts_with("error:") && !message.contains("panicked"), "{message}");
        }
    }
    assert!(String::from_utf8_lossy(&ink(&[&recent], "check").stderr).contains("newer version"));
}

#[test]
fn nothing_is_written() {
    let (a, b) = (save("w-a.inkboard", &clean_board()), save("w-b.inkboard", &overlapping_board()));
    let own = dir().join("w");
    std::fs::create_dir_all(&own).unwrap();
    for (name, from) in [("w-a.inkboard", &a), ("w-b.inkboard", &b)] {
        std::fs::copy(from, own.join(name)).unwrap();
    }
    let (a, b) = (own.join("w-a.inkboard"), own.join("w-b.inkboard"));
    let snapshot = |dir: &PathBuf| {
        let mut files: Vec<(String, Vec<u8>)> = std::fs::read_dir(dir)
            .unwrap()
            .filter_map(Result::ok)
            .filter(|e| e.path().is_file())
            .map(|e| (e.file_name().to_string_lossy().into_owned(), std::fs::read(e.path()).unwrap()))
            .collect();
        files.sort();
        files
    };
    let before = snapshot(&own);
    let _ = ink(&[&a], "check");
    let _ = ink(&[&a, &b], "diff");
    let _ = ink(&[&b], "check");
    assert_eq!(snapshot(&own), before, "a command created, removed or changed a file");
}

#[test]
fn diff_refuses_files_that_are_not_native_boards_and_check_reports_the_import_on_stderr() {
    let good = save("n-good.inkboard", &clean_board());
    let mmd = dir().join("n-flow.mmd");
    std::fs::write(&mmd, "flowchart TD\n  a --> b\n").unwrap();
    for out in [ink(&[&good, &mmd], "diff"), ink(&[&mmd, &mmd], "diff")] {
        assert_eq!(code(&out), 2);
        let message = String::from_utf8_lossy(&out.stderr);
        assert!(message.contains("not a native board"), "{message}");
    }
    // a file of another format is still checked, and what its import lost is said on stderr, not mixed into the result
    let canvas = dir().join("n-lossy.canvas");
    std::fs::write(&canvas, r#"{"nodes":[{"id":"a","type":"text","text":"x","x":0,"y":0,"width":100,"height":50},{"id":"b","type":"file","file":"x.png","x":200,"y":0,"width":100,"height":50}],"edges":[]}"#).unwrap();
    let out = ink(&[&canvas], "check");
    assert!(code(&out) <= 1, "{}", String::from_utf8_lossy(&out.stderr));
    assert!(String::from_utf8_lossy(&out.stderr).starts_with("note:"), "stderr: {}", String::from_utf8_lossy(&out.stderr));
    assert!(!text(&out).contains("note:"), "the note must not be on stdout: {}", text(&out));
}
