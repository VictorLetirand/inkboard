//! `ink convert`: the formats that cannot carry a web address say how many they left out.

use inkboard_core::{Align, BoxGeom, Document, Frame, Label, Object, Style};
use std::path::PathBuf;
use std::process::{Command, Output};

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("ink-cli-web-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir.join(name)
}

fn run(input: &PathBuf, output: &PathBuf) -> Output {
    Command::new(env!("CARGO_BIN_EXE_ink")).arg("convert").arg(input).arg(output).output().unwrap()
}

fn board(urls: usize) -> Document {
    let mut doc = Document::new("Web");
    for i in 0..3u8 {
        let mut o = Object::new_box(BoxGeom::Rect, Frame::new(f64::from(i) * 200.0, 0.0, 120.0, 60.0), Style::default(), Label::new("x", 18.0, Align::Center));
        if usize::from(i) < urls {
            o.url = Some("https://example.com/".to_owned());
        }
        doc.pages[0].objects.push(o);
    }
    doc
}

#[test]
fn a_format_without_a_place_for_addresses_says_how_many_were_left_out() {
    let input = temp("web.inkboard");
    inkboard_core::serial::save(&board(2), &input).unwrap();
    for ext in ["drawio", "excalidraw", "canvas", "mmd"] {
        let output = temp(&format!("web.{ext}"));
        let out = run(&input, &output);
        assert!(out.status.success(), "{ext}: {}", String::from_utf8_lossy(&out.stderr));
        let said = String::from_utf8_lossy(&out.stderr);
        assert!(said.contains("2 web address(es) are not kept"), "{ext}: {said}");
    }
}

#[test]
fn a_board_file_and_an_image_say_nothing_and_a_board_without_addresses_neither() {
    let input = temp("keep.inkboard");
    inkboard_core::serial::save(&board(2), &input).unwrap();
    let kept = temp("keep2.inkboard");
    let out = run(&input, &kept);
    assert!(out.status.success() && !String::from_utf8_lossy(&out.stderr).contains("web address"));
    assert_eq!(inkboard_core::serial::load(&kept).unwrap().pages[0].objects.iter().filter(|o| o.url.is_some()).count(), 2, "the native file keeps them");
    let none = temp("none.inkboard");
    inkboard_core::serial::save(&board(0), &none).unwrap();
    let out = run(&none, &temp("none.drawio"));
    assert!(out.status.success() && !String::from_utf8_lossy(&out.stderr).contains("web address"));
    // not "web.svg": an export goes through a temporary file named after the output without its extension, which the test beside this one
    // writes too
    let png = run(&input, &temp("image.svg"));
    assert!(png.status.success() && !String::from_utf8_lossy(&png.stderr).contains("web address"));
}
