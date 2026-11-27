//! Find bar (Ctrl+F): opening, stepping through results, jumping across pages, closing, and leaving the document alone.

use crate::tests::T;
use crate::tools::Tool;
use eframe::egui::{Event, Key, Modifiers};
use inkboard_core::text::RichText;
use inkboard_core::*;

fn note(t: &mut T, text: &str, x: f64, y: f64) -> Id {
    let label = Label { text: RichText::plain(text), ..Label::default() };
    t.app().ed.insert(Object::new_box(BoxGeom::Rect, Frame::new(x, y, 100.0, 60.0), Style::default(), label))
}

/// Page 1 holds "alpha one" and "alpha two"; page 2 holds "alpha three". Returns the ids in that order; page 1 is current.
fn board() -> (T, [Id; 3], Id) {
    let mut t = T::new();
    let a = note(&mut t, "alpha one", 0.0, 0.0);
    let b = note(&mut t, "alpha two", 200.0, 0.0);
    let first = t.app().ed.current.clone();
    let page2 = Page::new("Page 2");
    let second = page2.id.clone();
    t.app().ed.doc.pages.push(page2);
    t.app().ed.current = second;
    let c = note(&mut t, "alpha three", 5000.0, 4000.0);
    t.app().ed.current = first.clone();
    t.app().sel.clear();
    t.h.step();
    (t, [a, b, c], first)
}

fn type_text(t: &mut T, text: &str) {
    t.h.event(Event::Text(text.to_owned()));
    t.h.step();
    t.h.step();
}

fn open_and_search(t: &mut T, text: &str) {
    t.key_mod(Modifiers::COMMAND, Key::F);
    type_text(t, text);
}

fn current_index(t: &mut T) -> Option<usize> {
    t.app().search.as_ref().and_then(|s| s.index)
}

#[test]
fn ctrl_f_opens_the_bar_and_f_alone_still_means_laser() {
    let (mut t, _, _) = board();
    t.key_mod(Modifiers::COMMAND, Key::F);
    assert!(t.app().search.is_some(), "the find bar did not open");
    assert_ne!(t.app().tool, Tool::Laser);
    t.app().close_search();
    t.h.step();
    t.key(Key::F);
    assert!(t.app().search.is_none(), "F alone must not open the bar");
    assert_eq!(t.app().tool, Tool::Laser);
}

#[test]
fn typing_selects_the_first_result_and_enter_steps_and_wraps() {
    let (mut t, [a, b, c], first) = board();
    open_and_search(&mut t, "alpha");
    assert_eq!(t.app().search.as_ref().map(|s| s.hits.len()), Some(3));
    assert_eq!(current_index(&mut t), Some(0));
    assert_eq!(t.app().sel, vec![a.clone()]);
    t.key(Key::Enter);
    assert_eq!(t.app().sel, vec![b.clone()]);
    t.key(Key::Enter);
    assert_eq!(t.app().sel, vec![c.clone()]);
    assert_ne!(t.app().ed.current, first, "the jump did not change page");
    t.key(Key::Enter);
    assert_eq!(t.app().sel, vec![a.clone()], "Enter does not wrap around");
    assert_eq!(t.app().ed.current, first);
    t.key_mod(Modifiers::SHIFT, Key::Enter);
    assert_eq!(t.app().sel, vec![c], "Shift+Enter does not wrap backwards");
    t.key_mod(Modifiers::SHIFT, Key::Enter);
    assert_eq!(t.app().sel, vec![b]);
}

#[test]
fn a_jump_centers_the_object_without_refitting_the_page() {
    let (mut t, [_, _, c], _) = board();
    open_and_search(&mut t, "three");
    assert_eq!(t.app().sel, vec![c.clone()]);
    t.h.step();
    t.h.step();
    let bounds = t.app().ed.page().bounds_of(&[c]).expect("bounds");
    let view = t.app().ed.page().view;
    let (cx, cy) = (bounds.center().x * view.zoom + view.x, bounds.center().y * view.zoom + view.y);
    let (w, h) = (f64::from(t.app().canvas_size.0), f64::from(t.app().canvas_size.1));
    assert!((cx - w / 2.0).abs() < 2.0 && (cy - h / 2.0).abs() < 2.0, "object at ({cx}, {cy}) in a {w}x{h} canvas");
    assert!(view.zoom <= 1.0 + 1e-9, "zoom {}", view.zoom);
}

#[test]
fn escape_closes_the_bar() {
    let (mut t, _, _) = board();
    open_and_search(&mut t, "alpha");
    t.key(Key::Escape);
    assert!(t.app().search.is_none());
}

#[test]
fn no_match_shows_nothing_selected_and_no_index() {
    let (mut t, _, _) = board();
    open_and_search(&mut t, "zzz");
    assert_eq!(t.app().search.as_ref().map(|s| s.hits.len()), Some(0));
    assert_eq!(current_index(&mut t), None);
    assert!(t.app().sel.is_empty());
    t.key(Key::Enter);
    assert!(t.app().sel.is_empty());
}

#[test]
fn typing_f_in_the_bar_does_not_change_the_tool_and_delete_keeps_the_objects() {
    let (mut t, [a, _, _], _) = board();
    t.app().set_tool(Tool::Select);
    t.key_mod(Modifiers::COMMAND, Key::F);
    type_text(&mut t, "f");
    assert_eq!(t.app().tool, Tool::Select);
    assert_eq!(t.app().search.as_ref().map(|s| s.query.as_str()), Some("f"));
    t.app().sel = vec![a.clone()];
    t.key(Key::Delete);
    assert!(t.app().ed.page().get(&a).is_some(), "Delete acted on the board while typing in the bar");
}

#[test]
fn searching_never_modifies_the_document_or_the_undo_history() {
    let (mut t, _, first) = board();
    let objects: Vec<Vec<Object>> = t.app().ed.doc.pages.iter().map(|p| p.objects.clone()).collect();
    let revision = t.app().ed.revision();
    let (can_undo, can_redo) = (t.app().can_undo(), t.app().can_redo());
    open_and_search(&mut t, "alpha");
    for _ in 0..4 {
        t.key(Key::Enter);
    }
    t.key_mod(Modifiers::SHIFT, Key::Enter);
    t.key(Key::Escape);
    let after: Vec<Vec<Object>> = t.app().ed.doc.pages.iter().map(|p| p.objects.clone()).collect();
    assert_eq!(after, objects);
    assert_eq!(t.app().ed.revision(), revision);
    assert_eq!((t.app().can_undo(), t.app().can_redo()), (can_undo, can_redo));
    assert!(t.app().ed.doc.pages.iter().any(|p| p.id == first));
}

#[test]
fn the_bar_is_not_available_while_presenting() {
    let (mut t, _, _) = board();
    t.app().presenting = true;
    t.key_mod(Modifiers::COMMAND, Key::F);
    assert!(t.app().search.is_none());
    t.app().open_search();
    assert!(t.app().search.is_none());
}
