//! Links from an object to a page: setting and removing them, the badge, following a link, going back. Every test is read-only on the
//! user's data folder (no "new board", no autosave: `last_autosave` is pushed away).

use crate::render::Cam;
use crate::tests::T;
use eframe::egui::{self, Modifiers, vec2};
use inkboard_core::text::RichText;
use inkboard_core::*;

struct Board {
    t: T,
    first: Id,
    detail: Id,
    /// A shape of the first page linked to `detail`.
    source: Id,
}

fn app() -> T {
    let mut t = T::new();
    t.app().last_autosave = crate::platform::Instant::now() + std::time::Duration::from_hours(24);
    t
}

/// Page 1 holds `source` (linked to page 2) and a plain shape; page 2 is "Detail" and holds one shape. Page 1 is shown.
fn board() -> Board {
    let mut t = app();
    let first = t.app().ed.current.clone();
    let source = t.add_rect(200.0, 150.0, 120.0, 70.0);
    t.add_rect(500.0, 150.0, 120.0, 70.0);
    let detail = t.app().ed.add_page("Detail");
    t.add_rect(50.0, 50.0, 80.0, 40.0);
    t.app().ed.current = first.clone();
    assert!(t.app().ed.set_link(&source, Some(detail.clone())));
    t.app().sel.clear();
    t.h.step();
    t.h.step();
    Board { t, first, detail, source }
}

fn cam(t: &mut T) -> Cam {
    let view = t.app().ed.page().view;
    let rect = t.app().canvas_rect;
    Cam { origin: rect.min + vec2(view.x as f32, view.y as f32), zoom: view.zoom as f32 }
}

fn badge(t: &mut T, id: &Id) -> egui::Rect {
    let cam = cam(t);
    crate::links_ui::badge_rects(t.app(), &cam).into_iter().find(|b| b.object == *id).expect("the object has a badge").rect
}

fn click_badge(t: &mut T, id: &Id) {
    let at = badge(t, id).center();
    t.mv(at);
    t.button(at, true, Modifiers::NONE);
    t.button(at, false, Modifiers::NONE);
    t.h.step();
}

fn all_objects(t: &mut T) -> Vec<Vec<Object>> {
    t.app().ed.doc.pages.iter().map(|p| p.objects.clone()).collect()
}

fn set_text(t: &mut T, id: &Id, text: &str) {
    t.app().ed.update(id, |o| {
        if let Kind::Box(b) = &mut o.kind {
            b.label.text = RichText::plain(text);
        }
    });
}

#[test]
fn a_link_is_set_through_the_application_and_undone() {
    let mut b = board();
    let plain = b.t.objects()[1].id.clone();
    b.t.app().link_object(&plain, Some(b.detail.clone()));
    assert_eq!(b.t.app().ed.page().get(&plain).unwrap().link, Some(b.detail.clone()));
    assert!(b.t.app().ed.undo());
    assert_eq!(b.t.app().ed.page().get(&plain).unwrap().link, None);
    assert!(b.t.app().ed.redo());
    b.t.app().link_object(&plain, None);
    assert_eq!(b.t.app().ed.page().get(&plain).unwrap().link, None, "the link is removed");
    assert!(b.t.app().ed.undo());
    assert_eq!(b.t.app().ed.page().get(&plain).unwrap().link, Some(b.detail));
}

#[test]
fn clicking_the_badge_opens_the_page_and_back_returns_without_touching_the_document() {
    let mut b = board();
    let before = all_objects(&mut b.t);
    let (revision, can_undo) = (b.t.app().ed.revision(), b.t.app().can_undo());
    click_badge(&mut b.t, &b.source.clone());
    assert_eq!(b.t.app().ed.current, b.detail, "the badge did not open the page");
    assert_eq!(b.t.app().links.back, vec![b.first.clone()]);
    assert_eq!(all_objects(&mut b.t), before, "following a link changed the objects");
    assert_eq!((b.t.app().ed.revision(), b.t.app().can_undo()), (revision, can_undo), "following a link made an undo step");
    b.t.app().link_back();
    assert_eq!(b.t.app().ed.current, b.first);
    assert!(b.t.app().links.back.is_empty());
    assert_eq!(all_objects(&mut b.t), before);
}

#[test]
fn pressing_on_the_badge_never_starts_a_move() {
    let mut b = board();
    let source = b.source.clone();
    let frame = b.t.frame(&source);
    let at = badge(&mut b.t, &source).center();
    b.t.mv(at);
    b.t.button(at, true, Modifiers::NONE);
    assert!(b.t.app().drag.is_none(), "the press on the badge started a drag");
    b.t.mv(at + vec2(60.0, 40.0));
    b.t.button(at + vec2(60.0, 40.0), false, Modifiers::NONE);
    b.t.app().ed.current = b.first.clone();
    assert_eq!(b.t.frame(&source), frame, "the object moved");
}

#[test]
fn several_levels_go_back_one_at_a_time() {
    let mut b = board();
    let (first, detail) = (b.first.clone(), b.detail.clone());
    // from the detail page, a second link leads to a third page
    b.t.app().ed.current = detail.clone();
    let hop = b.t.add_rect(300.0, 300.0, 100.0, 60.0);
    let third = b.t.app().ed.add_page("Third");
    b.t.app().ed.current = detail.clone();
    assert!(b.t.app().ed.set_link(&hop, Some(third.clone())));
    b.t.app().ed.current = first.clone();
    b.t.h.step();
    b.t.app().follow_link(&b.source.clone());
    assert_eq!(b.t.app().ed.current, detail);
    b.t.app().follow_link(&hop);
    assert_eq!(b.t.app().ed.current, third);
    assert_eq!(b.t.app().links.back, vec![first.clone(), detail.clone()]);
    b.t.app().link_back();
    assert_eq!(b.t.app().ed.current, detail);
    b.t.app().link_back();
    assert_eq!(b.t.app().ed.current, first);
    b.t.app().link_back();
    assert_eq!(b.t.app().ed.current, first, "nothing left to go back to");
}

#[test]
fn back_skips_pages_that_no_longer_exist() {
    let mut b = board();
    b.t.app().follow_link(&b.source.clone());
    let detail = b.detail.clone();
    // the page we came from is deleted while we look at the detail
    let first = b.first.clone();
    b.t.app().ed.remove_page(&first);
    b.t.app().ed.current = detail.clone();
    b.t.app().link_back();
    assert_eq!(b.t.app().ed.current, detail, "back must stay where it is when the origin is gone");
    assert!(b.t.app().links.back.is_empty());
}

#[test]
fn following_validates_the_text_being_typed_and_ends_the_following_of_somebody() {
    let mut b = board();
    let plain = b.t.objects()[1].id.clone();
    b.t.app().start_editing(&plain, None);
    b.t.h.step();
    b.t.app().editing.as_mut().expect("editor").buf.push_str("typed before the jump");
    b.t.app().agent.remote.following = Some(3);
    b.t.app().follow_link(&b.source.clone());
    assert!(b.t.app().editing.is_none(), "the editor stayed open");
    assert_eq!(b.t.app().agent.remote.following, None, "the following of a participant went on");
    let text = b.t.app().ed.doc.pages[0].get(&plain).and_then(|o| if let Kind::Box(x) = &o.kind { Some(x.label.text.to_plain()) } else { None });
    assert_eq!(text.as_deref(), Some("typed before the jump"));
}

#[test]
fn a_deleted_page_gives_a_broken_link_that_does_not_jump_and_undo_repairs() {
    let mut b = board();
    let detail = b.detail.clone();
    b.t.app().ed.remove_page(&detail);
    b.t.app().ed.current = b.first.clone();
    b.t.h.step();
    assert_eq!(b.t.app().ed.page().get(&b.source).unwrap().link, Some(detail.clone()), "the link is kept");
    assert!(b.t.app().link_is_broken(&b.source));
    assert!(b.t.app().link_tooltip(&b.source).contains("deleted"), "{}", b.t.app().link_tooltip(&b.source));
    let before = all_objects(&mut b.t);
    click_badge(&mut b.t, &b.source.clone());
    assert_eq!(b.t.app().ed.current, b.first, "a broken link jumped");
    assert!(b.t.app().links.back.is_empty());
    assert_eq!(all_objects(&mut b.t), before);
    assert!(b.t.app().ed.undo(), "undo the page deletion");
    b.t.h.step();
    assert!(!b.t.app().link_is_broken(&b.source));
    click_badge(&mut b.t, &b.source.clone());
    assert_eq!(b.t.app().ed.current, detail, "the repaired link works again");
}

#[test]
fn a_locked_object_keeps_its_link_but_its_badge_still_works() {
    let mut b = board();
    let source = b.source.clone();
    b.t.app().ed.set_locked(std::slice::from_ref(&source), true);
    b.t.app().link_object(&source, None);
    assert_eq!(b.t.app().ed.page().get(&source).unwrap().link, Some(b.detail.clone()), "the link of a locked object was removed");
    let plain = b.t.objects()[1].id.clone();
    b.t.app().ed.set_locked(std::slice::from_ref(&plain), true);
    b.t.app().link_object(&plain, Some(b.detail.clone()));
    assert_eq!(b.t.app().ed.page().get(&plain).unwrap().link, None, "a link was put on a locked object");
    click_badge(&mut b.t, &source);
    assert_eq!(b.t.app().ed.current, b.detail);
}

#[test]
fn read_only_forbids_setting_and_removing_but_not_following() {
    let mut b = board();
    let plain = b.t.objects()[1].id.clone();
    b.t.app().ed.set_read_only(true);
    b.t.app().link_object(&plain, Some(b.detail.clone()));
    assert_eq!(b.t.app().ed.page().get(&plain).unwrap().link, None);
    b.t.app().link_object(&b.source.clone(), None);
    assert_eq!(b.t.app().ed.page().get(&b.source).unwrap().link, Some(b.detail.clone()));
    click_badge(&mut b.t, &b.source.clone());
    assert_eq!(b.t.app().ed.current, b.detail, "following must work in read-only mode");
}

#[test]
fn no_badge_in_presentation_in_screenshots_or_on_hidden_layers() {
    let mut b = board();
    let cam = cam(&mut b.t);
    assert_eq!(crate::links_ui::badge_rects(b.t.app(), &cam).len(), 1);
    b.t.app().presenting = true;
    assert!(crate::links_ui::badge_rects(b.t.app(), &cam).is_empty(), "a badge in the presentation");
    b.t.app().presenting = false;
    b.t.app().screenshot = Some(std::path::PathBuf::from("never-written.png"));
    assert!(crate::links_ui::badge_rects(b.t.app(), &cam).is_empty(), "a badge in a screenshot");
    b.t.app().screenshot = None;
    let mut layers = b.t.app().ed.page().layers.clone();
    layers[0].visible = false;
    b.t.app().ed.set_layers(layers);
    assert!(crate::links_ui::badge_rects(b.t.app(), &cam).is_empty(), "a badge on a hidden layer");
}

#[test]
fn a_link_is_not_followed_in_presentation() {
    let mut b = board();
    let at = badge(&mut b.t, &b.source.clone()).center();
    b.t.app().presenting = true;
    b.t.app().follow_link(&b.source.clone());
    assert_eq!(b.t.app().ed.current, b.first, "a link was followed during the presentation");
    let _ = at;
}

#[test]
fn copies_and_duplicates_keep_the_link() {
    let mut b = board();
    let source = b.source.clone();
    b.t.app().sel = vec![source.clone()];
    b.t.app().copy_selection();
    assert_eq!(b.t.app().clipboard[0].link, Some(b.detail.clone()), "the clipboard lost the link");
    let copies = b.t.app().ed.duplicate(std::slice::from_ref(&source), inkboard_core::Pt::new(30.0, 30.0));
    assert_eq!(b.t.app().ed.page().get(&copies[0]).unwrap().link, Some(b.detail.clone()));
    let cam = cam(&mut b.t);
    assert_eq!(crate::links_ui::badge_rects(b.t.app(), &cam).len(), 2);
}

#[test]
fn the_badge_stays_on_screen_on_a_small_object_and_at_low_zoom() {
    let mut b = board();
    let source = b.source.clone();
    for zoom in [1.0, 0.25, 0.05, 4.0] {
        let view = b.t.app().ed.page().view;
        b.t.app().set_view(View { zoom, ..view });
        b.t.h.step();
        let rect = badge(&mut b.t, &source);
        assert!((rect.width() - crate::links_ui::BADGE).abs() < 0.01, "the badge changes size with the zoom: {rect:?}");
    }
    // a tiny object: the badge is centered on its corner and does not hide it
    let tiny = b.t.add_rect(900.0, 400.0, 6.0, 6.0);
    assert!(b.t.app().ed.set_link(&tiny, Some(b.detail.clone())));
    b.t.app().set_view(View { x: 300.0, y: 150.0, zoom: 1.0 });
    b.t.h.step();
    let rect = badge(&mut b.t, &tiny);
    let object = {
        let cam = cam(&mut b.t);
        let bounds = b.t.app().ed.page().bounds_of(std::slice::from_ref(&tiny)).expect("bounds");
        cam.rect_s(bounds)
    };
    assert!(rect.center().x >= object.right() - 0.01 && rect.center().y <= object.top() + 0.01, "{rect:?} vs {object:?}");
}

#[test]
fn the_title_card_with_the_back_button_fits_at_1024_and_420_wide() {
    for size in [(1024.0, 700.0), (420.0, 700.0)] {
        let mut h = egui_kittest::Harness::builder().with_size(vec2(size.0, size.1)).build_eframe(|cc| {
            let mut app = crate::app::App::build(cc, None, None, false);
            app.system_image = || None;
            app
        });
        h.step();
        h.step();
        let mut t = T { h };
        t.app().last_autosave = crate::platform::Instant::now() + std::time::Duration::from_hours(24);
        let current = t.app().ed.current.clone();
        t.app().links.back.push(current);
        for _ in 0..3 {
            t.h.step();
        }
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(size.0, size.1));
        let area = |t: &T, name: &str| t.h.ctx.memory(|m| m.area_rect(egui::Id::new(name))).unwrap_or_else(|| panic!("{name} not shown"));
        let (title, tools) = (area(&t, "title"), area(&t, "tools"));
        assert!(screen.expand(0.5).contains_rect(title), "{size:?}: the title card leaves the window: {title:?}");
        let overlap = title.intersect(tools);
        assert!(!(overlap.width() > 0.5 && overlap.height() > 0.5), "{size:?}: the title card {title:?} covers the tools {tools:?}");
        assert!(set_text_marker(&mut t), "the Back button is shown");
    }
}

fn set_text_marker(t: &mut T) -> bool {
    use egui_kittest::kittest::Queryable;
    t.h.query_by_label("Back").is_some()
}

#[test]
fn setting_a_link_back_and_forth_keeps_the_file_round_trip() {
    let mut b = board();
    let doc = b.t.app().ed.doc.clone();
    assert_eq!(inkboard_core::serial::from_json(&inkboard_core::serial::to_json(&doc, false)).unwrap(), doc);
    set_text(&mut b.t, &b.source.clone(), "Linked");
    let doc = b.t.app().ed.doc.clone();
    assert_eq!(inkboard_core::serial::required_version(&doc), 4);
}

fn right_click(t: &mut T, at: egui::Pos2) {
    t.mv(at);
    t.h.event(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Secondary, pressed: true, modifiers: Modifiers::NONE });
    t.h.step();
    t.h.event(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Secondary, pressed: false, modifiers: Modifiers::NONE });
    for _ in 0..3 {
        t.h.step();
    }
}

/// Rectangles of the widgets that react to clicks (the menu entries are painted by hand and have no label in the accessibility tree).
fn clickable(t: &T) -> Vec<egui::Rect> {
    use egui_kittest::kittest::NodeT;
    t.h.root()
        .children_recursive()
        .filter_map(|n| {
            let node = n.accesskit_node();
            let b = node.bounding_box()?;
            node.data().supports_action(egui::accesskit::Action::Click).then(|| {
                egui::Rect::from_min_max(
                    egui::pos2(inkboard_core::num::f32(b.x0), inkboard_core::num::f32(b.y0)),
                    egui::pos2(inkboard_core::num::f32(b.x1), inkboard_core::num::f32(b.y1)),
                )
            })
        })
        .collect()
}

fn click_at(t: &mut T, at: egui::Pos2) {
    t.mv(at);
    t.button(at, true, Modifiers::NONE);
    t.button(at, false, Modifiers::NONE);
    for _ in 0..3 {
        t.h.step();
    }
}

#[test]
fn the_context_menu_links_to_another_page_and_removes_the_link() {
    use egui_kittest::kittest::Queryable;
    let mut b = board();
    let plain = b.t.objects()[1].id.clone();
    let at = b.t.at(560.0, 185.0);
    right_click(&mut b.t, at);
    assert_eq!(b.t.app().sel, vec![plain.clone()], "the right click selected the object");
    // the sub-menu button is a real button; its entries (one per other page) appear to its right
    let button = b.t.h.get_by_label_contains("Link to page");
    let button_rect = {
        use egui_kittest::kittest::NodeT;
        let r = button.accesskit_node().bounding_box().expect("box");
        egui::Rect::from_min_max(egui::pos2(r.x0 as f32, r.y0 as f32), egui::pos2(r.x1 as f32, r.y1 as f32))
    };
    button.click();
    for _ in 0..3 {
        b.t.h.step();
    }
    let entry = clickable(&b.t)
        .into_iter()
        .find(|r| r.left() >= button_rect.right() - 2.0 && (r.height() - 32.0).abs() < 1.0 && (r.top() - button_rect.top()).abs() < 40.0)
        .expect("an entry for the page Detail");
    click_at(&mut b.t, entry.center());
    assert_eq!(b.t.app().ed.page().get(&plain).unwrap().link, Some(b.detail.clone()), "the menu did not set the link");

    right_click(&mut b.t, at);
    let button_rect = {
        use egui_kittest::kittest::NodeT;
        let r = b.t.h.get_by_label_contains("Link to page").accesskit_node().bounding_box().expect("box");
        egui::Rect::from_min_max(egui::pos2(r.x0 as f32, r.y0 as f32), egui::pos2(r.x1 as f32, r.y1 as f32))
    };
    // "Remove link" is the entry just below the sub-menu button
    let remove = clickable(&b.t)
        .into_iter()
        .filter(|r| r.top() >= button_rect.bottom() - 1.0 && r.left() <= button_rect.left() + 1.0)
        .min_by(|x, y| x.top().total_cmp(&y.top()))
        .expect("Remove link");
    click_at(&mut b.t, remove.center());
    assert_eq!(b.t.app().ed.page().get(&plain).unwrap().link, None, "the menu did not remove the link");
    assert!(b.t.app().ed.undo(), "removing the link is undoable");
    assert_eq!(b.t.app().ed.page().get(&plain).unwrap().link, Some(b.detail));
}
