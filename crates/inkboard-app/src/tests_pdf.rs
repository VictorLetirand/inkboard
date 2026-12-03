//! Importing a PDF to annotate it: one page per PDF page, drawn off the interface thread, cancellable, and safe with hostile files.

use crate::tests::T;
use crate::tests_ui::isolated_in;
use eframe::egui::{Event, Key, Modifiers, PointerButton, pos2};
use egui_kittest::kittest::Queryable;
use inkboard_core::*;
use std::path::PathBuf;
use std::time::{Duration, Instant};

fn app() -> T {
    let mut t = T::new();
    t.app().last_autosave = crate::platform::Instant::now() + Duration::from_hours(24);
    t
}

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("inkboard-pdf-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir.join(name)
}

/// A PDF of `pages` pages (200 x 100 points) written to a file.
pub(crate) fn pdf_file(name: &str, pages: usize) -> PathBuf {
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="100" viewBox="0 0 200 100"><rect width="200" height="100" fill="#ffffff"/><rect x="20" y="20" width="100" height="40" fill="#cc0000"/></svg>"##;
    let bytes = inkboard_formats::raster::svgs_to_pdf(&vec![svg.to_owned(); pages]).expect("a PDF");
    let path = temp(name);
    std::fs::write(&path, bytes).unwrap();
    path
}

/// Frames until the import is over (the interface goes on meanwhile), at most `seconds` (four times that on a slow CI runner, where the
/// whole suite takes minutes: the limit is only there to end a test that hangs).
fn finish(t: &mut T, seconds: u64) {
    let seconds = seconds * 4;
    let started = Instant::now();
    while t.app().pdf_job.is_some() && started.elapsed() < Duration::from_secs(seconds) {
        t.h.step();
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(t.app().pdf_job.is_none(), "the import did not end");
}

fn toast(t: &mut T) -> String {
    t.app().toast.as_ref().map_or_else(String::new, |(m, _)| m.clone())
}

#[test]
fn a_pdf_adds_one_locked_background_page_per_page_and_is_one_undo_step() {
    let mut t = app();
    let existing = t.add_rect(10.0, 10.0, 50.0, 50.0);
    let before = t.app().ed.doc.pages.len();
    t.app().start_pdf_import(&pdf_file("three.pdf", 3));
    finish(&mut t, 30);
    let doc = t.app().ed.doc.clone();
    assert_eq!(doc.pages.len(), before + 3, "one page per PDF page");
    assert!(doc.pages[0].get(&existing).is_some(), "what was there is untouched");
    for page in &doc.pages[before..] {
        assert_eq!(page.objects.len(), 1);
        let o = &page.objects[0];
        let Kind::Image(img) = &o.kind else { panic!("an image") };
        assert!(o.locked, "the picture cannot be moved by a stray click");
        assert!(page.layer(&o.layer).is_some_and(|l| l.locked), "on a locked layer");
        assert_eq!(doc.assets[&img.asset].mime, "image/png");
        assert!((img.frame.w - 200.0).abs() < 0.5 && (img.frame.h - 100.0).abs() < 0.5, "the size of the page: {:?}", img.frame);
        assert!(page.layers.len() == 2, "an annotation layer is there too");
    }
    assert!(toast(&mut t).contains('3'), "{}", toast(&mut t));
    assert!(t.app().ed.undo(), "one step");
    assert_eq!(t.app().ed.doc.pages.len(), before, "and it takes the pages back");
}

#[test]
fn annotations_go_over_the_page_and_the_page_stays_put() {
    let mut t = app();
    t.app().start_pdf_import(&pdf_file("one.pdf", 1));
    finish(&mut t, 30);
    let page = t.app().ed.doc.pages.len() - 1;
    t.app().ed.current = t.app().ed.doc.pages[page].id.clone();
    let note = t.add_rect(30.0, 30.0, 50.0, 30.0);
    let p = t.app().ed.page().clone();
    assert!(p.index_of(&note).unwrap() > 0, "above the picture");
    // the picture cannot be picked up by a click or moved by a drag: it is locked, and its layer too
    assert!(p.is_locked(&p.objects[0]));
    let before = t.frame(&p.objects[0].id.clone());
    t.drag((100.0, 50.0), (160.0, 90.0));
    assert_eq!(t.frame(&p.objects[0].id.clone()), before, "a drag over the picture does not move it");
}

#[test]
fn the_import_runs_beside_the_interface_with_a_progress_and_a_cancel() {
    let mut t = app();
    let before = t.app().ed.doc.clone();
    t.app().start_pdf_import(&pdf_file("many.pdf", 40));
    assert!(t.app().pdf_job.is_some(), "started at once");
    assert_eq!(t.app().ed.doc, before, "nothing is applied before the end");
    // the window of the progress is there and the frames go on
    t.h.step();
    t.h.step();
    t.h.get_by_label("Cancel").click();
    for _ in 0..5 {
        t.h.step();
    }
    assert!(t.app().pdf_job.is_none(), "cancelled");
    assert_eq!(t.app().ed.doc, before, "a cancelled import leaves the board as it was");
    // and a new one can start
    t.app().start_pdf_import(&pdf_file("again.pdf", 2));
    finish(&mut t, 30);
    assert_eq!(t.app().ed.doc.pages.len(), before.pages.len() + 2);
}

#[test]
fn hostile_files_are_refused_with_a_reason_and_leave_everything_as_it_was() {
    let mut t = app();
    let before = t.app().ed.doc.clone();
    let good = std::fs::read(pdf_file("good.pdf", 2)).unwrap();
    let mut noise = vec![0u8; 20_000];
    for (i, b) in noise.iter_mut().enumerate() {
        *b = (i.wrapping_mul(2_654_435_761) >> 13) as u8;
    }
    let cases: Vec<(&str, Vec<u8>)> = vec![
        ("empty.pdf", Vec::new()),
        ("text.pdf", b"this is not a PDF".to_vec()),
        ("noise.pdf", noise),
        ("truncated.pdf", good[..good.len() / 3].to_vec()),
        ("header-only.pdf", b"%PDF-1.7\n".to_vec()),
    ];
    for (name, bytes) in cases {
        let path = temp(name);
        std::fs::write(&path, bytes).unwrap();
        t.app().start_pdf_import(&path);
        finish(&mut t, 30);
        assert_eq!(t.app().ed.doc, before, "{name}");
        assert!(!toast(&mut t).is_empty(), "{name}: the reason is shown");
    }
    // a file that is too large is refused without being read
    let huge = temp("huge.pdf");
    let file = std::fs::File::create(&huge).unwrap();
    file.set_len(80 << 20).unwrap();
    drop(file);
    t.app().start_pdf_import(&huge);
    finish(&mut t, 30);
    assert!(toast(&mut t).contains("larger"), "{}", toast(&mut t));
    assert_eq!(t.app().ed.doc, before);
    let _ = std::fs::remove_file(huge);
    // a file that is not there
    t.app().start_pdf_import(&temp("missing.pdf"));
    finish(&mut t, 30);
    assert_eq!(t.app().ed.doc, before);
}

#[test]
fn it_is_refused_in_read_only_mode_and_while_another_import_runs() {
    let mut t = app();
    t.app().ed.set_read_only(true);
    t.app().start_pdf_import(&pdf_file("ro.pdf", 1));
    assert!(t.app().pdf_job.is_none());
    assert!(toast(&mut t).contains("read-only"), "{}", toast(&mut t));
    t.app().ed.set_read_only(false);
    t.app().start_pdf_import(&pdf_file("first.pdf", 30));
    let first = t.app().pdf_job.is_some();
    t.app().start_pdf_import(&pdf_file("second.pdf", 1));
    assert!(first && t.app().pdf_job.is_some());
    finish(&mut t, 30);
    assert_eq!(t.app().ed.doc.pages.len(), 1 + 30, "only the first one was imported");
}

#[test]
fn replacing_the_board_while_a_pdf_is_being_read_cancels_it() {
    isolated_in("tests_pdf", "replacing_the_board_while_a_pdf_is_being_read_cancels_it", |_| {
        let mut t = app();
        t.app().start_pdf_import(&pdf_file("slow.pdf", 60));
        assert!(t.app().pdf_job.is_some());
        t.app().new_document();
        assert!(t.app().pdf_job.is_none(), "the board it was for is gone");
        for _ in 0..10 {
            t.h.step();
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(t.app().ed.doc.pages.len(), 1, "nothing arrived on the new board");
    });
}

/// Frames for `ms` milliseconds, the import going on beside them.
fn frames_for(t: &mut T, ms: u64) {
    let started = Instant::now();
    while started.elapsed() < Duration::from_millis(ms) {
        t.h.step();
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn text_of(t: &mut T, id: &Id) -> String {
    let Kind::Box(b) = &t.app().ed.doc.pages[0].get(id).unwrap().kind else { unreachable!() };
    b.label.text.to_plain()
}

#[test]
fn the_pages_wait_for_the_end_of_a_text_being_typed_and_the_text_is_kept() {
    let mut t = app();
    let a = t.add_rect(100.0, 100.0, 400.0, 120.0);
    t.app().start_pdf_import(&pdf_file("typing.pdf", 2));
    t.app().start_editing(&a, None);
    t.h.step();
    t.h.event(Event::Text("typed while it reads".to_owned()));
    frames_for(&mut t, 2_000);
    assert_eq!(t.app().ed.doc.pages.len(), 1, "nothing is added while a text is being typed");
    assert!(t.app().pdf_job.is_some(), "the import waits, with its window");
    assert!(t.app().editing.is_some(), "the typing is not ended for it");
    t.h.event(Event::Text(" and more".to_owned()));
    t.h.step();
    t.app().commit_editing();
    finish(&mut t, 30);
    assert_eq!(t.app().ed.doc.pages.len(), 3, "the pages arrive once the typing is over");
    assert_eq!(text_of(&mut t, &a), "typed while it reads and more");
}

#[test]
fn the_pages_wait_for_a_gesture_in_progress() {
    let mut t = app();
    t.app().start_pdf_import(&pdf_file("gesture.pdf", 2));
    t.app().drag = Some(crate::tools::Drag::Pan { from: eframe::egui::pos2(0.0, 0.0), view: View { x: 0.0, y: 0.0, zoom: 1.0 } });
    frames_for(&mut t, 2_000);
    assert_eq!(t.app().ed.doc.pages.len(), 1, "nothing is added during a gesture");
    assert!(t.app().pdf_job.is_some());
    t.app().drag = None;
    finish(&mut t, 30);
    assert_eq!(t.app().ed.doc.pages.len(), 3);
}

#[test]
fn escape_that_leaves_a_text_or_closes_another_box_does_not_cancel_the_import() {
    let mut t = app();
    let a = t.add_rect(100.0, 100.0, 400.0, 120.0);
    t.app().start_pdf_import(&pdf_file("escape-text.pdf", 60));
    t.app().start_editing(&a, None);
    t.h.step();
    t.h.key_press(Key::Escape);
    t.h.step();
    t.h.step();
    assert!(t.app().pdf_job.is_some(), "still reading after Escape left the text");
    finish(&mut t, 60);
    assert_eq!(t.app().ed.doc.pages.len(), 61);
    let mut t = app();
    t.app().start_pdf_import(&pdf_file("escape-box.pdf", 60));
    t.app().dialog = Some(crate::app::Dialog::ConfirmNew);
    t.h.step();
    t.h.key_press(Key::Escape);
    t.h.step();
    t.h.step();
    assert!(t.app().pdf_job.is_some(), "still reading after Escape in a box");
    // Escape does not close this box in the harness, and the pages wait while it is open
    t.app().dialog = None;
    finish(&mut t, 60);
    assert_eq!(t.app().ed.doc.pages.len(), 61);
}

#[test]
fn a_board_that_became_read_only_meanwhile_gets_no_pages() {
    let mut t = app();
    let before = t.app().ed.doc.clone();
    t.app().start_pdf_import(&pdf_file("late-ro.pdf", 2));
    t.app().ed.set_read_only(true);
    finish(&mut t, 30);
    assert_eq!(t.app().ed.doc, before, "nothing is written");
    assert!(toast(&mut t).contains("read-only"), "{}", toast(&mut t));
}

/// The entry is below the visible part of the menu (the query cannot reach it), so the sources are read: the key of the menu, and the
/// French entry that goes with it, end with the ellipsis of the other entries that open a dialog.
#[test]
fn the_entry_that_opens_a_file_dialog_ends_with_an_ellipsis_in_both_languages() {
    for (name, source) in [("chrome.rs", include_str!("chrome.rs")), ("i18n_fr.rs", include_str!("i18n_fr.rs"))] {
        let key = "\"Import a PDF to annotate";
        let at = source.find(key).unwrap_or_else(|| panic!("{name}: the key is there")) + key.len();
        assert_eq!(source[at..].chars().next(), Some('\u{2026}'), "{name}: the key ends with an ellipsis, not a dot");
    }
    let table = include_str!("i18n_fr.rs");
    let at = table.find("(\"Import a PDF to annotate").unwrap();
    let line = &table[at..table[at..].find('\n').map_or(table.len(), |n| at + n)];
    assert!(line.contains("\u{2026}\"),"), "the French text ends with an ellipsis: {line}");
}

#[test]
fn the_pages_wait_while_a_box_is_open_and_a_formula_being_edited_is_kept() {
    let mut t = app();
    t.app().insert_formula("x^2", None).unwrap();
    let id = t.app().ed.doc.pages[0].objects[0].id.clone();
    t.app().start_pdf_import(&pdf_file("formula.pdf", 2));
    t.app().dialog = Some(crate::app::Dialog::Formula { src: "y^3".to_owned(), editing: Some(id.clone()), preview: crate::app::FormulaPreview::default() });
    frames_for(&mut t, 2_000);
    assert_eq!(t.app().ed.doc.pages.len(), 1, "nothing is added while a box is open");
    assert!(t.app().pdf_job.is_some(), "the import waits");
    t.h.get_by_label("Apply").click();
    t.h.step();
    finish(&mut t, 30);
    assert_eq!(t.app().ed.doc.pages.len(), 3, "the pages arrive once the box is closed");
    let Kind::Image(image) = &t.app().ed.doc.pages[0].get(&id).unwrap().kind else { unreachable!() };
    assert_eq!(image.latex.as_deref(), Some("y^3"), "what was typed is applied");
}

#[test]
fn the_pages_wait_while_a_style_value_is_held_and_the_change_keeps_its_own_undo_step() {
    let mut t = app();
    let a = t.add_rect(400.0, 300.0, 100.0, 80.0);
    t.app().sel = vec![a.clone()];
    t.h.step();
    let width = |t: &mut T| t.app().ed.doc.pages[0].get(&a).unwrap().style.width;
    let before = width(&mut t);
    t.app().start_pdf_import(&pdf_file("slider.pdf", 2));
    // the pointer held on the style panel, a value being slid
    let at = pos2(30.0, 200.0);
    t.h.event(Event::PointerMoved(at));
    t.h.event(Event::PointerButton { pos: at, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    t.h.step();
    t.app().live_apply(&|o| o.style.width = 9.0);
    frames_for(&mut t, 2_000);
    assert!(t.app().drag.is_none() && t.app().prop_edit.is_some(), "a value is held, not a gesture on the board");
    assert_eq!(t.app().ed.doc.pages.len(), 1, "nothing is added while a value is held");
    t.h.event(Event::PointerButton { pos: at, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    finish(&mut t, 30);
    assert_eq!(t.app().ed.doc.pages.len(), 3);
    assert!(t.app().ed.undo());
    assert_eq!((t.app().ed.doc.pages.len(), width(&mut t)), (1, 9.0), "the last step is the import");
    assert!(t.app().ed.undo());
    assert!((width(&mut t) - before).abs() < f64::EPSILON, "the one before is the style");
}
