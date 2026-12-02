//! The notices (F1): the right one opens, nothing is changed by it, and no button is left without one.

use crate::app::Dialog;
use crate::help_texts::ENTRIES;
use crate::i18n::{Lang, set_for_thread};
use crate::tests::T;
use crate::tools::Tool;
use eframe::egui::{self, Event, Key, Modifiers, PointerButton};
use egui_kittest::kittest::{NodeT, Queryable};
use inkboard_core::*;

fn shown(t: &mut T) -> Option<&'static str> {
    t.app().help.as_ref().expect("a notice is open").shown
}

fn f1(t: &mut T) {
    t.h.key_press(Key::F1);
    for _ in 0..3 {
        t.h.step();
    }
}

fn close(t: &mut T) {
    t.h.key_press(Key::Escape);
    for _ in 0..2 {
        t.h.step();
    }
    assert!(t.app().help.is_none(), "Escape closes the notice");
}

/// The middle of the widget marked with `key` on the last frame.
fn spot(t: &mut T, key: &str) -> egui::Pos2 {
    t.h.step();
    crate::help::marked(&t.h.ctx).into_iter().find(|(_, k)| k == key).unwrap_or_else(|| panic!("nothing marked {key:?}")).0.center()
}

fn over(t: &mut T, key: &str) {
    let at = spot(t, key);
    t.mv(at);
    t.h.step();
}

#[test]
fn f1_on_a_button_opens_its_notice_and_elsewhere_the_list() {
    let mut t = T::new();
    for (key, id) in [("Arrow — snaps to shapes", "arrow"), ("Undo", "undo"), ("Fit all", "fit"), ("Share", "share")] {
        over(&mut t, key);
        f1(&mut t);
        assert_eq!(shown(&mut t), Some(id), "F1 on {key:?}");
        close(&mut t);
    }
    let middle = t.h.ctx.content_rect().center();
    t.mv(middle);
    f1(&mut t);
    assert_eq!(shown(&mut t), None, "the list of notices");
    close(&mut t);
}

#[test]
fn f1_in_a_menu_closes_it_and_triggers_nothing() {
    let mut t = T::new();
    let a = t.add_rect(100.0, 100.0, 200.0, 100.0);
    let at = t.at(101.0, 150.0);
    t.mv(at);
    for pressed in [true, false] {
        t.h.event(Event::PointerButton { pos: at, button: PointerButton::Secondary, pressed, modifiers: Modifiers::NONE });
        t.h.step();
    }
    t.h.step();
    let before = (t.app().ed.doc.clone(), t.app().ed.revision());
    over(&mut t, "Turn into a frame");
    f1(&mut t);
    assert_eq!(shown(&mut t), Some("frame"));
    assert_eq!((t.app().ed.doc.clone(), t.app().ed.revision()), before, "nothing changed");
    assert_eq!(t.app().sel, [a], "the selection stays");
    assert!(crate::help::marked(&t.h.ctx).iter().all(|(_, k)| k != "Turn into a frame"), "the menu closed");
    // the keys of the board do nothing while a notice is open
    t.h.key_press(Key::Delete);
    t.h.step();
    assert_eq!(t.app().ed.doc, before.0);
    close(&mut t);
}

#[test]
fn a_text_being_typed_and_a_box_being_filled_in_are_left_as_they_were() {
    let mut t = T::new();
    let a = t.add_rect(100.0, 100.0, 400.0, 120.0);
    t.app().start_editing(&a, None);
    t.h.step();
    t.h.event(Event::Text("before".to_owned()));
    t.h.step();
    f1(&mut t);
    assert!(t.app().help.is_some() && t.app().editing.is_some(), "the notice opens and the typing is not ended");
    t.h.event(Event::Text("zzz".to_owned()));
    t.h.step();
    close(&mut t);
    assert!(t.app().editing.is_some(), "Escape closed the notice only");
    t.h.event(Event::Text(" after".to_owned()));
    t.h.step();
    t.app().commit_editing();
    let Kind::Box(b) = &t.app().ed.page().get(&a).unwrap().kind else { panic!("a box") };
    assert_eq!(b.label.text.to_plain(), "before after");

    t.app().dialog = Some(Dialog::WebAddress { id: a.clone(), text: "https://example.com".to_owned(), error: None });
    t.h.step();
    t.h.step();
    f1(&mut t);
    t.h.key_press(Key::Enter);
    t.h.step();
    close(&mut t);
    let Some(Dialog::WebAddress { text, .. }) = &t.app().dialog else { panic!("the box is still open") };
    assert_eq!(text, "https://example.com");
}

#[test]
fn the_list_is_narrowed_by_what_is_typed_and_leads_to_a_notice() {
    let mut t = T::new();
    let middle = t.h.ctx.content_rect().center();
    t.mv(middle);
    f1(&mut t);
    t.h.event(Event::Text("mini-map".to_owned()));
    t.h.step();
    t.h.step();
    t.h.get_by_label("Mini-map").click();
    t.h.step();
    t.h.step();
    assert_eq!(shown(&mut t), Some("minimap"));
    close(&mut t);
}

fn touch_event(t: &mut T, phase: egui::TouchPhase, p: egui::Pos2) {
    t.h.event(Event::Touch { device_id: egui::TouchDeviceId(0), id: egui::TouchId(0), phase, pos: p, force: None });
}

/// A finger put down on `p`, kept still for `steps` frames (a quarter of a second each), then lifted.
fn hold(t: &mut T, p: egui::Pos2, steps: usize) {
    touch_event(t, egui::TouchPhase::Start, p);
    t.mv(p);
    t.button(p, true, Modifiers::NONE);
    for _ in 0..steps {
        t.h.step();
    }
}

fn lift(t: &mut T, p: egui::Pos2) {
    touch_event(t, egui::TouchPhase::End, p);
    t.button(p, false, Modifiers::NONE);
    t.h.step();
    t.h.step();
}

#[test]
fn a_long_touch_opens_the_notice_without_pressing_the_button_and_a_tap_still_presses_it() {
    let mut t = T::new();
    let at = spot(&mut t, "Arrow — snaps to shapes");
    assert_eq!(t.app().tool, Tool::Select);
    hold(&mut t, at, 5);
    assert_eq!(shown(&mut t), Some("arrow"), "the notice of the button under the finger");
    lift(&mut t, at);
    assert!(t.app().help.is_some(), "lifting the finger does not close it");
    assert_eq!(t.app().tool, Tool::Select, "the button was not pressed");
    close(&mut t);

    // a short touch is a tap: no notice, the button works
    hold(&mut t, at, 1);
    lift(&mut t, at);
    assert!(t.app().help.is_none());
    assert_eq!(t.app().tool, Tool::Arrow);
}

#[test]
fn a_long_touch_that_moves_or_lands_on_the_board_opens_no_notice() {
    let mut t = T::new();
    let board = t.h.ctx.content_rect().center();
    hold(&mut t, board, 6);
    lift(&mut t, board);
    assert!(t.app().help.is_none(), "the board has no notice, not even the list");

    let at = spot(&mut t, "Fit all");
    touch_event(&mut t, egui::TouchPhase::Start, at);
    t.mv(at);
    t.button(at, true, Modifiers::NONE);
    let away = at + egui::vec2(40.0, 0.0);
    touch_event(&mut t, egui::TouchPhase::Move, away);
    t.mv(away);
    for _ in 0..5 {
        t.h.step();
    }
    assert!(t.app().help.is_none(), "a finger that moves is dragging");
    lift(&mut t, away);
}

#[test]
fn f3_is_left_to_searches_and_opens_nothing_by_default() {
    let mut t = T::new();
    let at = spot(&mut t, "Undo");
    t.mv(at);
    t.h.key_press(Key::F3);
    t.h.step();
    t.h.step();
    assert!(t.app().help.is_none(), "F3 is not the notice key");
}

#[test]
fn the_shortcut_can_be_changed() {
    let mut t = T::new();
    let (map, warnings) = crate::keymap::Keymap::from_json(r#"{"version":1,"bindings":{"view.help":["F7"]}}"#).unwrap();
    assert_eq!(warnings, 0);
    t.app().keymap = map;
    t.h.key_press(Key::F1);
    t.h.step();
    assert!(t.app().help.is_none(), "F1 no longer");
    t.h.key_press(Key::F7);
    t.h.step();
    assert!(t.app().help.is_some());
}

#[test]
fn every_notice_has_both_texts_and_points_to_notices_that_exist() {
    set_for_thread(Some(Lang::Fr));
    // a few titles are the same word in both languages
    let same = ["Zoom", "Table", "Image", "Pages", "Notices", "Actions", "Opacity", "Kanban", "Rectangle", "Ellipse", "Triangle"];
    for entry in ENTRIES {
        for english in [entry.title, entry.body] {
            assert!(!english.is_empty(), "{}", entry.id);
            assert!(crate::i18n::t(english) != english || same.contains(&english), "{}: no French for {english:?}", entry.id);
        }
        for other in entry.see {
            assert!(crate::help::entry(other).is_some(), "{}: unknown {other}", entry.id);
        }
    }
    set_for_thread(None);
}

/// Everything marked on a screen is known, and every clickable widget the toolkit declares lies under a mark.
fn all_explained(t: &mut T, screen: &str, missing: &mut Vec<String>) {
    for _ in 0..3 {
        t.h.step();
    }
    let marks = crate::help::marked(&t.h.ctx);
    for (_, key) in &marks {
        if crate::help::entry_for(key).is_none() {
            missing.push(format!("{screen}: no notice for the mark {key:?}"));
        }
    }
    let clickable = egui_kittest::kittest::By::new().predicate(|node| {
        use egui::accesskit::Role;
        matches!(node.role(), Role::Button | Role::CheckBox | Role::RadioButton | Role::Link | Role::Slider | Role::TextInput | Role::MultilineTextInput)
    });
    for node in t.h.query_all(clickable) {
        let at = node.rect().center();
        // what a list has scrolled out of its window cannot be seen, so cannot be pointed at
        let scrolled_out = marks.iter().any(|(r, k)| k == "dialog.shortcuts" && at.y > r.bottom() && at.x > r.left() && at.x < r.right());
        if !scrolled_out && !marks.iter().any(|(r, _)| r.expand(1.0).contains(at)) {
            missing.push(format!("{screen}: {:?} {:?} at {at:?}", node.accesskit_node().role(), node.accesskit_node().label()));
        }
    }
}

#[test]
fn nothing_that_can_be_clicked_is_without_a_notice() {
    // tall enough that no panel or menu scrolls: what is out of sight cannot be pointed at, and is not marked
    let mut t = crate::tests_polish::window(1400.0, 3000.0);
    let mut missing = Vec::new();
    all_explained(&mut t, "empty board", &mut missing);
    let a = t.add_rect(0.0, 0.0, 200.0, 120.0);
    let b = t.add_rect(400.0, 0.0, 200.0, 120.0);
    let link = t.app().ed.connect(&a, &b);
    for (screen, sel) in [("a selected shape", vec![a.clone()]), ("two selected shapes", vec![a.clone(), b.clone()]), ("a selected arrow", vec![link])] {
        t.app().sel = sel;
        all_explained(&mut t, screen, &mut missing);
    }
    t.app().sel = vec![a.clone()];
    t.app().layers_open = true;
    all_explained(&mut t, "layers", &mut missing);
    t.app().layers_open = false;
    t.app().sel.clear();
    let menu = t.app().menu_popup.expect("the menu button");
    egui::Popup::open_id(&t.h.ctx, menu);
    all_explained(&mut t, "main menu", &mut missing);
    egui::Popup::close_all(&t.h.ctx);
    let page = t.app().ed.current.clone();
    for (screen, dialog) in [
        ("rename a page", Dialog::RenamePage { id: page, name: "P".to_owned() }),
        ("web address", Dialog::WebAddress { id: a.clone(), text: String::new(), error: None }),
        ("unsaved", Dialog::ConfirmNew),
        ("shortcuts", Dialog::Shortcuts { filter: String::new(), recording: None }),
        ("mermaid", Dialog::Mermaid { text: "flowchart LR\n A-->B".to_owned(), new_board: false, error: None }),
        ("formula", Dialog::Formula { src: "x^2".to_owned(), editing: None, preview: crate::app::FormulaPreview::default() }),
    ] {
        t.app().dialog = Some(dialog);
        all_explained(&mut t, screen, &mut missing);
    }
    t.app().dialog = None;
    t.app().open_export("png");
    all_explained(&mut t, "export", &mut missing);
    t.app().dialog = None;
    t.app().open_search();
    all_explained(&mut t, "search", &mut missing);
    t.app().search = None;
    t.app().open_join_window(None);
    all_explained(&mut t, "join", &mut missing);
    t.app().join.window = None;
    t.app().share.open = true;
    all_explained(&mut t, "share", &mut missing);
    t.app().share.open = false;
    t.app().palette.open = true;
    all_explained(&mut t, "icon library", &mut missing);
    t.app().palette.open = false;
    t.app().minimap.on = true;
    all_explained(&mut t, "mini-map", &mut missing);
    assert!(missing.is_empty(), "{} without a notice:\n{}", missing.len(), missing.join("\n"));
}
