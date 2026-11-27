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

#[test]
fn a_jump_selects_the_whole_group_and_centers_on_the_found_object() {
    let mut t = T::new();
    let a = note(&mut t, "beta one", 0.0, 0.0);
    let b = note(&mut t, "beta two", 600.0, 0.0);
    t.app().ed.group(&[a.clone(), b.clone()]);
    t.h.step();
    open_and_search(&mut t, "two");
    let mut sel = t.app().sel.clone();
    sel.sort_by(|x, y| x.0.cmp(&y.0));
    let mut want = vec![a, b.clone()];
    want.sort_by(|x, y| x.0.cmp(&y.0));
    assert_eq!(sel, want, "the whole group must be selected");
    let bounds = t.app().ed.page().bounds_of(&[b]).expect("bounds");
    let view = t.app().ed.page().view;
    let cx = bounds.center().x * view.zoom + view.x;
    assert!((cx - f64::from(t.app().canvas_size.0) / 2.0).abs() < 2.0, "not centered on the found object: {cx}");
}

#[test]
fn a_jump_validates_the_text_being_edited_first() {
    let (mut t, [a, b, _], _) = board();
    t.app().start_editing(&a, None);
    t.h.step();
    assert!(t.app().editing.is_some(), "setup: no editor open");
    t.app().open_search();
    t.app().search.as_mut().expect("bar").query = "two".to_owned();
    t.h.step();
    t.h.step();
    assert!(t.app().editing.is_none(), "the editor stayed open on the old object");
    assert_eq!(t.app().sel, vec![b]);
}

fn sized_app(size: (f32, f32)) -> T {
    let mut h = egui_kittest::Harness::builder().with_size(eframe::egui::vec2(size.0, size.1)).build_eframe(|cc| {
        let mut app = crate::app::App::build(cc, None, None, false);
        app.system_image = || None;
        app
    });
    h.step();
    h.step();
    let mut t = T { h };
    t.app().fit_pending = false;
    t.h.step();
    t
}

fn area(t: &T, name: &str) -> eframe::egui::Rect {
    t.h.ctx.memory(|m| m.area_rect(eframe::egui::Id::new(name))).unwrap_or_else(|| panic!("{name} not shown"))
}

#[test]
fn the_bar_covers_neither_the_toolbar_nor_the_title_at_1024_and_420_wide() {
    for size in [(1024.0, 700.0), (420.0, 700.0)] {
        let mut t = sized_app(size);
        t.key_mod(Modifiers::COMMAND, Key::F);
        for _ in 0..3 {
            t.h.step();
        }
        let screen = eframe::egui::Rect::from_min_size(eframe::egui::Pos2::ZERO, eframe::egui::vec2(size.0, size.1));
        let bar = area(&t, "find_bar");
        assert!(screen.expand(0.5).contains_rect(bar), "{size:?}: the bar leaves the window: {bar:?}");
        for card in ["title", "tools"] {
            let other = area(&t, card);
            let overlap = bar.intersect(other);
            assert!(!(overlap.width() > 0.5 && overlap.height() > 0.5), "{size:?}: the bar {bar:?} covers {card} {other:?}");
        }
    }
}

#[test]
fn an_editor_in_read_only_mode_can_still_search_and_jump() {
    // the editor of a read-only guest refuses every modification; the search only moves the view
    let (mut t, [a, b, c], first) = board();
    t.app().ed.set_read_only(true);
    open_and_search(&mut t, "alpha");
    assert_eq!(t.app().sel, vec![a]);
    t.key(Key::Enter);
    assert_eq!(t.app().sel, vec![b]);
    t.key(Key::Enter);
    assert_eq!(t.app().sel, vec![c]);
    assert_ne!(t.app().ed.current, first, "the jump to another page did not happen");
}
