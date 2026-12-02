//! `ink convert board.inkboard schema.mmd`: the Mermaid export through the command line.

use inkboard_core::{Align, Arrowhead, BoxGeom, Connector, Document, End, Frame, Kind, Label, Object, Pt, Style};
use std::path::PathBuf;
use std::process::{Command, Output};

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("ink-cli-mermaid-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir.join(name)
}

fn run(args: &[&PathBuf]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_ink")).arg("convert").args(args).output().unwrap()
}

fn board() -> Document {
    let mut doc = Document::new("Plan");
    let shape = |x: f64, text: &str| Object::new_box(BoxGeom::Rect, Frame::new(x, 0.0, 120.0, 60.0), Style::default(), Label::new(text, 18.0, Align::Center));
    let (a, b) = (shape(0.0, "Start \"here\""), shape(300.0, "Finish"));
    let mut c = Connector::new(End::bound(a.id.clone()), End::bound(b.id.clone()));
    c.head_end = Arrowhead::Triangle;
    c.label = Some(Label::new("go; now", 15.0, Align::Center));
    let page = &mut doc.pages[0];
    page.objects.push(Object::new(Kind::Connector(c), Style::default()));
    page.objects.push(Object::new_pen(vec![Pt::new(0.0, 100.0), Pt::new(20.0, 120.0)], false, Style::default()));
    page.objects.extend([a, b]);
    doc
}

#[test]
fn a_board_is_written_as_a_flowchart_that_says_what_it_left_out() {
    let (input, output) = (temp("plan.inkboard"), temp("plan.mmd"));
    inkboard_core::serial::save(&board(), &input).unwrap();
    let out = run(&[&input, &output]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let text = std::fs::read_to_string(&output).unwrap();
    assert_eq!(text, "flowchart LR\n    n1[\"Start #quot;here#quot;\"]\n    n2[\"Finish\"]\n    n1 -->|\"go#59; now\"| n2\n");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("1 freehand stroke"), "the skipped stroke must be reported: {stderr}");
    // the same board always gives the same file
    let again = temp("plan2.mmd");
    assert!(run(&[&input, &again]).status.success());
    assert_eq!(std::fs::read_to_string(&again).unwrap(), text);
}

#[test]
fn a_page_without_shapes_is_refused_without_writing_anything() {
    let (input, output) = (temp("empty.inkboard"), temp("empty.mmd"));
    inkboard_core::serial::save(&Document::new("Empty"), &input).unwrap();
    let out = run(&[&input, &output]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("nothing to export"));
    assert!(!output.exists());
}

#[test]
fn a_mermaid_file_converts_to_mermaid_and_back_to_the_same_diagram() {
    let (src, board_file, out) = (temp("in.mmd"), temp("mid.inkboard"), temp("out.mmd"));
    std::fs::write(&src, "flowchart TD\n  a[\"Alpha\"] -->|\"x\"| b{\"Beta\"}\n  b --> c((\"Gamma\"))\n").unwrap();
    assert!(run(&[&src, &board_file]).status.success());
    assert!(run(&[&board_file, &out]).status.success());
    let text = std::fs::read_to_string(&out).unwrap();
    for part in ["[\"Alpha\"]", "{\"Beta\"}", "((\"Gamma\"))", "-->|\"x\"|"] {
        assert!(text.contains(part), "{part} missing from {text}");
    }
}
