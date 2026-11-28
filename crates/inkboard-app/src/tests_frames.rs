//! Frames: a rectangle marked as a frame carries what is entirely inside it when it moves. Every test keeps off the user's data
//! folder (`last_autosave` is pushed away).

use crate::tests::T;
use eframe::egui::{Key, Modifiers};
use inkboard_core::*;

fn app() -> T {
    let mut t = T::new();
    t.app().last_autosave = crate::platform::Instant::now() + std::time::Duration::from_hours(24);
    t.app().set_view(View { x: 0.0, y: 0.0, zoom: 1.0 });
    t
}

fn make_frame(t: &mut T, id: &Id) {
    t.app().ed.update(id, |o| {
        if let Kind::Box(b) = &mut o.kind {
            b.is_frame = true;
        }
    });
}

/// A frame at (300, 100) 400 x 300, with `inside` entirely in it, `half` across its border and `outside` away from it.
struct Scene {
    t: T,
    frame: Id,
    inside: Id,
    half: Id,
    outside: Id,
}

fn scene() -> Scene {
    let mut t = app();
    let frame = t.add_rect(300.0, 100.0, 400.0, 300.0);
    let inside = t.add_rect(320.0, 140.0, 80.0, 50.0);
    let half = t.add_rect(660.0, 140.0, 80.0, 50.0);
    let outside = t.add_rect(900.0, 140.0, 80.0, 50.0);
    make_frame(&mut t, &frame);
    t.app().sel.clear();
    t.h.step();
    Scene { t, frame, inside, half, outside }
}

fn at(t: &mut T, id: &Id) -> (f64, f64) {
    let f = t.frame(id);
    (f.x, f.y)
}

const EMPTY_BODY: (f64, f64) = (600.0, 330.0);

#[test]
fn dragging_a_frame_carries_what_is_entirely_inside_and_is_one_undo_step() {
    let mut s = scene();
    s.t.drag(EMPTY_BODY, (EMPTY_BODY.0 + 100.0, EMPTY_BODY.1 + 50.0));
    assert_eq!(at(&mut s.t, &s.frame), (400.0, 150.0));
    assert_eq!(at(&mut s.t, &s.inside), (420.0, 190.0), "carried");
    assert_eq!(at(&mut s.t, &s.half), (660.0, 140.0), "across the border: left");
    assert_eq!(at(&mut s.t, &s.outside), (900.0, 140.0));
    s.t.key_mod(Modifiers::COMMAND, Key::Z);
    assert_eq!(at(&mut s.t, &s.frame), (300.0, 100.0), "one undo brings the frame back");
    assert_eq!(at(&mut s.t, &s.inside), (320.0, 140.0), "and what it carried");
    s.t.key_mod(Modifiers::COMMAND, Key::Y);
    assert_eq!(at(&mut s.t, &s.inside), (420.0, 190.0), "redo moves them again together");
}

#[test]
fn a_rectangle_that_is_not_a_frame_carries_nothing() {
    let mut s = scene();
    s.t.app().ed.update(&s.frame.clone(), |o| {
        if let Kind::Box(b) = &mut o.kind {
            b.is_frame = false;
        }
    });
    s.t.drag(EMPTY_BODY, (EMPTY_BODY.0 + 100.0, EMPTY_BODY.1));
    assert_eq!(at(&mut s.t, &s.frame), (400.0, 100.0));
    assert_eq!(at(&mut s.t, &s.inside), (320.0, 140.0), "existing rectangles do not change");
}

#[test]
fn ctrl_moves_the_frame_alone() {
    let mut s = scene();
    s.t.drag_mods(EMPTY_BODY, (EMPTY_BODY.0 + 100.0, EMPTY_BODY.1), Modifiers::COMMAND);
    assert_eq!(at(&mut s.t, &s.frame), (400.0, 100.0));
    assert_eq!(at(&mut s.t, &s.inside), (320.0, 140.0));
}

#[test]
fn locked_content_stays_and_bound_arrows_follow() {
    let mut s = scene();
    let locked = s.t.add_rect(500.0, 300.0, 40.0, 40.0);
    s.t.app().ed.update(&locked, |o| o.locked = true);
    let arrow = s.t.app().ed.connect(&s.inside, &s.outside);
    s.t.app().sel.clear();
    s.t.drag(EMPTY_BODY, (EMPTY_BODY.0 + 100.0, EMPTY_BODY.1));
    assert_eq!(at(&mut s.t, &s.inside), (420.0, 140.0));
    assert_eq!(at(&mut s.t, &locked), (500.0, 300.0), "a locked object is left where it is");
    let page = s.t.app().ed.page().clone();
    let Kind::Connector(c) = &page.get(&arrow).unwrap().kind else { unreachable!() };
    let path = page.connector_path(c).unwrap();
    assert!(path[0].x > 420.0 && path.last().unwrap().x < 950.0, "the arrow follows its shapes: {path:?}");
}

#[test]
fn nested_frames_travel_together() {
    let mut s = scene();
    let inner = s.t.add_rect(420.0, 220.0, 200.0, 140.0);
    make_frame(&mut s.t, &inner);
    let deep = s.t.add_rect(440.0, 250.0, 40.0, 30.0);
    s.t.app().sel.clear();
    // a point of the outer frame that the inner one does not cover
    s.t.drag((660.0, 380.0), (700.0, 400.0));
    assert_eq!(at(&mut s.t, &s.frame), (340.0, 120.0));
    assert_eq!(at(&mut s.t, &inner), (460.0, 240.0), "the inner frame is carried");
    assert_eq!(at(&mut s.t, &deep), (480.0, 270.0), "and what it holds");
    assert_eq!(at(&mut s.t, &s.inside), (360.0, 160.0));
    s.t.key_mod(Modifiers::COMMAND, Key::Z);
    assert_eq!(at(&mut s.t, &deep), (440.0, 250.0), "one undo for all of it");
}

#[test]
fn resizing_or_deleting_a_frame_leaves_its_content() {
    let mut s = scene();
    s.t.app().sel = vec![s.frame.clone()];
    s.t.app().delete_selection();
    assert!(s.t.app().ed.page().get(&s.frame).is_none());
    assert_eq!(at(&mut s.t, &s.inside), (320.0, 140.0), "content is still there");
    assert!(s.t.app().ed.page().get(&s.inside).is_some());
    // resize: the content does not follow
    let mut s = scene();
    s.t.app().ed.update(&s.frame.clone(), |o| {
        if let Kind::Box(b) = &mut o.kind {
            b.frame.w += 100.0;
        }
    });
    assert_eq!(at(&mut s.t, &s.inside), (320.0, 140.0));
}

#[test]
fn the_keyboard_moves_a_frame_with_its_content_and_ctrl_alone() {
    let mut s = scene();
    s.t.app().sel = vec![s.frame.clone()];
    s.t.h.step();
    s.t.key_mod(Modifiers::SHIFT, Key::ArrowRight);
    assert_eq!(at(&mut s.t, &s.frame), (310.0, 100.0));
    assert_eq!(at(&mut s.t, &s.inside), (330.0, 140.0), "carried by the keys too");
    s.t.key_mod(Modifiers::SHIFT, Key::ArrowDown);
    s.t.key_mod(Modifiers::COMMAND, Key::Z);
    assert_eq!(at(&mut s.t, &s.inside), (330.0, 140.0), "one undo per key press");
    s.t.key_mod(Modifiers::COMMAND | Modifiers::SHIFT, Key::ArrowRight);
    assert_eq!(at(&mut s.t, &s.frame), (320.0, 100.0));
    assert_eq!(at(&mut s.t, &s.inside), (330.0, 140.0), "Ctrl: the frame alone");
}

#[test]
fn duplicating_and_copying_a_frame_takes_its_content() {
    let mut s = scene();
    let before = s.t.objects().len();
    s.t.app().sel = vec![s.frame.clone()];
    s.t.app().run_action(crate::keymap::Action::Duplicate);
    assert_eq!(s.t.objects().len(), before + 2, "the frame and what is inside");
    let copies: Vec<Object> = s.t.objects().into_iter().skip(before).collect();
    assert_eq!(copies.iter().filter(|o| o.is_frame()).count(), 1, "the copy is a frame too");
    // copy and paste
    let mut s = scene();
    s.t.app().sel = vec![s.frame.clone()];
    s.t.app().copy_selection();
    s.t.app().paste();
    assert_eq!(s.t.objects().len(), before + 2);
    // the original is untouched in both cases
    assert_eq!(at(&mut s.t, &s.inside), (320.0, 140.0));
}

#[test]
fn alt_drag_copies_the_frame_with_its_content() {
    let mut s = scene();
    let before = s.t.objects().len();
    s.t.drag_mods(EMPTY_BODY, (EMPTY_BODY.0 + 500.0, EMPTY_BODY.1), Modifiers::ALT);
    assert_eq!(s.t.objects().len(), before + 2);
    assert_eq!(at(&mut s.t, &s.frame), (300.0, 100.0), "the original stays");
    assert_eq!(at(&mut s.t, &s.inside), (320.0, 140.0));
}

#[test]
fn the_menu_turns_a_rectangle_into_a_frame_and_releases_it_with_one_undo_each() {
    let mut t = app();
    let r = t.add_rect(100.0, 100.0, 200.0, 100.0);
    t.app().set_frame(&r, true);
    assert!(t.app().ed.page().get(&r).unwrap().is_frame());
    t.key_mod(Modifiers::COMMAND, Key::Z);
    assert!(!t.app().ed.page().get(&r).unwrap().is_frame());
    t.app().set_frame(&r, true);
    t.app().set_frame(&r, false);
    assert!(!t.app().ed.page().get(&r).unwrap().is_frame());
    // not on another shape, not on a locked object, not in read-only mode
    let e = t.app().ed.insert(Object::new_box(BoxGeom::Ellipse, Frame::new(0.0, 0.0, 50.0, 50.0), Style::default(), Label::default()));
    t.app().set_frame(&e, true);
    assert!(!t.app().ed.page().get(&e).unwrap().is_frame());
    t.app().ed.update(&r, |o| o.locked = true);
    t.app().set_frame(&r, true);
    assert!(!t.app().ed.page().get(&r).unwrap().is_frame(), "a locked object is left alone");
}

fn cut(s: &mut Scene) {
    s.t.h.event(eframe::egui::Event::Cut);
    s.t.h.step();
}

#[test]
fn cutting_a_frame_takes_its_content_and_pasting_gives_it_back_once() {
    let mut s = scene();
    let before = s.t.objects().len();
    s.t.app().sel = vec![s.frame.clone()];
    cut(&mut s);
    let left: Vec<Id> = s.t.objects().iter().map(|o| o.id.clone()).collect();
    assert_eq!(left.len(), before - 2, "the frame and what is inside left the board");
    assert!(!left.contains(&s.inside) && !left.contains(&s.frame));
    s.t.app().paste();
    assert_eq!(s.t.objects().len(), before, "pasted once: no duplicate");
    // one undo step brings back what the cut took
    let mut s = scene();
    s.t.app().sel = vec![s.frame.clone()];
    cut(&mut s);
    assert!(s.t.app().ed.undo());
    assert_eq!(s.t.objects().len(), before);
    assert_eq!(at(&mut s.t, &s.inside), (320.0, 140.0));
}

#[test]
fn a_cut_leaves_locked_content_on_the_board_and_out_of_the_clipboard_but_a_copy_takes_it() {
    let mut s = scene();
    let locked = s.t.add_rect(330.0, 300.0, 40.0, 40.0);
    s.t.app().ed.update(&locked, |o| o.locked = true);
    let before = s.t.objects().len();
    s.t.app().sel = vec![s.frame.clone()];
    s.t.app().copy_selection();
    assert!(s.t.app().clipboard.iter().any(|o| o.id == locked), "a copy takes it");
    s.t.app().sel = vec![s.frame.clone()];
    cut(&mut s);
    let left: Vec<Id> = s.t.objects().iter().map(|o| o.id.clone()).collect();
    assert!(left.contains(&locked), "still on the board");
    assert_eq!(left.len(), before - 2);
    assert!(s.t.app().clipboard.iter().all(|o| o.id != locked), "not in the clipboard");
    assert_eq!(s.t.app().clipboard.len(), 2);
}

#[test]
fn delete_takes_only_the_frame_and_a_selected_locked_object_is_still_only_copied_by_a_cut() {
    let mut s = scene();
    let before = s.t.objects().len();
    s.t.app().sel = vec![s.frame.clone()];
    s.t.app().delete_selection();
    assert_eq!(s.t.objects().len(), before - 1, "Delete removes the frame alone");
    let mut s = scene();
    s.t.app().ed.update(&s.outside, |o| o.locked = true);
    s.t.app().sel = vec![s.outside.clone()];
    cut(&mut s);
    assert!(s.t.objects().iter().any(|o| o.id == s.outside), "a locked selection stays");
    assert_eq!(s.t.app().clipboard.len(), 1);
}

/// A frame is a rectangle that looks like any other: on screen, a mark above its corner says what it is.
#[test]
fn a_frame_shows_a_mark_above_its_corner_and_nothing_else_does() {
    let mut s = scene();
    let marks = |t: &mut T| {
        let app = t.app();
        let v = app.ed.page().view;
        let origin = app.canvas_rect.min + eframe::egui::vec2(inkboard_core::num::f32(v.x), inkboard_core::num::f32(v.y));
        let cam = crate::render::Cam { origin, zoom: inkboard_core::num::f32(v.zoom) };
        (crate::links_ui::frame_marks(app, &cam), cam.rect_s(Rect::new(300.0, 100.0, 400.0, 300.0)))
    };
    let (found, frame) = marks(&mut s.t);
    assert_eq!(found.len(), 1, "the one frame, not the other rectangles");
    assert!(found[0].bottom() <= frame.top(), "above the frame, where it hides no title: {:?} {frame:?}", found[0]);
    assert!((found[0].left() - frame.left()).abs() < 12.0 && frame.top() - found[0].bottom() < 12.0, "at its top left corner");
    s.t.app().presenting = true;
    assert!(marks(&mut s.t).0.is_empty(), "not in a presentation");
}
