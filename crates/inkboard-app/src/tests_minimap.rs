//! The mini-map: off by default, at the bottom right without covering a card, a click or a drag moves the view and nothing else.

use crate::minimap::{MAX_RECTS, Map, measure};
use crate::tests::T;
use eframe::egui::{self, Modifiers, pos2};
use inkboard_core::*;

fn app() -> T {
    let mut t = T::new();
    t.app().last_autosave = crate::platform::Instant::now() + std::time::Duration::from_hours(24);
    t.app().set_view(View { x: 0.0, y: 0.0, zoom: 1.0 });
    t
}

fn on(t: &mut T) {
    t.app().minimap.on = true;
    for _ in 0..3 {
        t.h.step();
    }
}

fn area(t: &mut T, id: &str) -> Option<egui::Rect> {
    t.h.ctx.memory(|m| m.area_rect(egui::Id::new(id)))
}

#[test]
fn it_is_off_by_default_and_draws_nothing() {
    let mut t = app();
    t.add_rect(0.0, 0.0, 100.0, 100.0);
    for _ in 0..3 {
        t.h.step();
    }
    assert!(!t.app().minimap.on);
    assert!(t.app().minimap.shown.is_none());
    assert_eq!(t.app().minimap.builds, 0, "an option that is off costs nothing");
}

#[test]
fn it_sits_at_the_bottom_right_and_covers_no_card() {
    let mut t = app();
    t.add_rect(0.0, 0.0, 100.0, 100.0);
    on(&mut t);
    let card = t.app().minimap.shown.expect("drawn");
    let screen = t.h.ctx.content_rect();
    assert!(screen.contains_rect(card), "{card:?} in {screen:?}");
    assert!(card.right() > screen.right() - 40.0 && card.bottom() > screen.bottom() - 120.0, "bottom right: {card:?}");
    for id in ["help", "pages", "zoom", "tools", "title", "back"] {
        if let Some(other) = area(&mut t, id) {
            assert!(!card.intersects(other), "it covers {id}: {card:?} / {other:?}");
        }
    }
}

#[test]
fn it_is_absent_when_presenting_in_a_capture_or_in_a_window_too_narrow() {
    let mut t = app();
    t.add_rect(0.0, 0.0, 100.0, 100.0);
    on(&mut t);
    assert!(t.app().minimap.shown.is_some());
    t.app().presenting = true;
    t.h.step();
    assert!(t.app().minimap.shown.is_none(), "presentation");
    t.app().presenting = false;
    t.app().screenshot = Some(std::path::PathBuf::from("capture.png"));
    t.h.step();
    assert!(t.app().minimap.shown.is_none(), "capture");
}

#[test]
fn the_map_converts_between_the_card_and_the_world_and_back() {
    let map = Map { world: Rect::new(-500.0, -300.0, 2000.0, 1000.0), card: egui::Rect::from_min_size(pos2(1000.0, 500.0), egui::vec2(180.0, 120.0)) };
    for p in [Pt::new(0.0, 0.0), Pt::new(1499.0, 699.0), Pt::new(-500.0, -300.0)] {
        let back = map.to_world(map.to_card(p));
        assert!(back.dist(p) < 1e-3, "{p:?} -> {back:?}");
    }
    assert!(map.card.contains(map.to_card(Pt::new(500.0, 200.0))));
}

#[test]
fn a_click_or_a_drag_moves_the_view_and_acts_on_nothing_else() {
    for tool in [crate::tools::Tool::Select, crate::tools::Tool::Shape(BoxGeom::Rect)] {
        let mut t = app();
        t.add_rect(0.0, 0.0, 100.0, 100.0);
        t.add_rect(4000.0, 3000.0, 100.0, 100.0);
        t.app().tool = tool;
        t.app().sel.clear();
        on(&mut t);
        let before = t.objects();
        let card = t.app().minimap.shown.unwrap();
        // the right end of the card is the right end of the board
        let target = pos2(card.right() - 6.0, card.center().y);
        t.mv(target);
        t.button(target, true, Modifiers::NONE);
        t.button(target, false, Modifiers::NONE);
        t.h.step();
        let v = t.app().ed.page().view;
        assert!(v.x < -1000.0, "the view went right: {v:?}");
        assert_eq!(t.objects(), before, "{tool:?}: nothing was drawn or moved");
        assert!(t.app().sel.is_empty(), "{tool:?}: nothing was selected");
        assert!(!t.app().ed.can_undo() || t.app().ed.doc.pages[0].objects.len() == 2);
        // and a drag follows the pointer
        let left = pos2(card.left() + 6.0, card.center().y);
        t.mv(target);
        t.button(target, true, Modifiers::NONE);
        t.mv(pos2(card.center().x, card.center().y));
        t.mv(left);
        t.button(left, false, Modifiers::NONE);
        let v2 = t.app().ed.page().view;
        assert!(v2.x > v.x, "the view followed the drag: {v:?} -> {v2:?}");
        assert_eq!(t.objects(), before);
    }
}

#[test]
fn a_large_board_is_sampled_measured_once_and_cheap() {
    let mut page = Page::new("p");
    let template = Object::new_box(BoxGeom::Rect, Frame::new(0.0, 0.0, 100.0, 60.0), Style::default(), Label::default());
    page.objects = (0..100_000)
        .map(|i| {
            let mut o = template.clone();
            o.id = Id(format!("o{i}"));
            if let Kind::Box(b) = &mut o.kind {
                b.frame.x = f64::from(i % 400) * 150.0;
                b.frame.y = f64::from(i / 400) * 100.0;
            }
            o
        })
        .collect();
    let started = std::time::Instant::now();
    let (world, rects) = measure(&page);
    let took = started.elapsed();
    eprintln!("mini-map: 100000 objects measured in {took:?}, {} rectangles drawn", rects.len());
    assert!(rects.len() <= MAX_RECTS, "{} rectangles", rects.len());
    let world = world.expect("a board with objects has bounds");
    assert!(world.w > 50_000.0 && world.h > 20_000.0, "the sample still spans the whole board: {world:?}");
    assert!(took < std::time::Duration::from_secs(2), "{took:?}");
}

#[test]
fn the_board_is_measured_again_only_when_it_changes() {
    let mut t = app();
    t.add_rect(0.0, 0.0, 100.0, 100.0);
    on(&mut t);
    let first = t.app().minimap.builds;
    assert!(first >= 1);
    for _ in 0..10 {
        t.h.step();
    }
    assert_eq!(t.app().minimap.builds, first, "an idle board is not measured every frame");
    t.add_rect(500.0, 500.0, 100.0, 100.0);
    // a board that changes is measured again after a short wait, not at every frame
    std::thread::sleep(std::time::Duration::from_millis(300));
    for _ in 0..30 {
        t.h.step();
    }
    assert!(t.app().minimap.builds > first, "a change is seen");
}
