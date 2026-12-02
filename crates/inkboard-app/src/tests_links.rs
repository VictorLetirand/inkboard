//! Links from an object to a page: setting and removing them, the badge, following a link, going back. Every test is read-only on the
//! user's data folder (no "new board", no autosave: `last_autosave` is pushed away).

use crate::render::Cam;
use crate::tests::T;
use eframe::egui::{self, Modifiers, vec2};
use inkboard_core::text::RichText;
use inkboard_core::*;
use inkboard_core::{Connector, End, Style};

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
fn a_page_of_the_trail_is_reached_in_one_step_and_the_pages_after_it_leave_the_trail() {
    let mut b = board();
    let (first, detail) = (b.first.clone(), b.detail.clone());
    b.t.app().ed.current = detail.clone();
    let hop = b.t.add_rect(300.0, 300.0, 100.0, 60.0);
    let third = b.t.app().ed.add_page("Third");
    b.t.app().ed.current = detail.clone();
    assert!(b.t.app().ed.set_link(&hop, Some(third.clone())));
    b.t.app().ed.current = first.clone();
    b.t.app().follow_link(&b.source.clone());
    b.t.app().follow_link(&hop);
    assert_eq!(b.t.app().links.back, vec![first.clone(), detail.clone()]);
    b.t.app().link_back_to(0);
    assert_eq!(b.t.app().ed.current, first, "the first page of the trail");
    assert!(b.t.app().links.back.is_empty(), "nothing is left to go back to");
    b.t.app().follow_link(&b.source.clone());
    b.t.app().follow_link(&hop);
    b.t.app().link_back_to(1);
    assert_eq!(b.t.app().ed.current, detail, "the second page of the trail");
    assert_eq!(b.t.app().links.back, vec![first], "the page we left stays in the trail");
    b.t.app().link_back_to(7);
    assert_eq!(b.t.app().ed.current, detail, "an index out of the trail does nothing");
}

#[test]
fn a_click_on_a_tab_shortens_the_trail_to_that_page_or_empties_it() {
    let mut b = board();
    let (first, detail) = (b.first.clone(), b.detail.clone());
    b.t.app().ed.current = detail.clone();
    let hop = b.t.add_rect(300.0, 300.0, 100.0, 60.0);
    let third = b.t.app().ed.add_page("Third");
    b.t.app().ed.current = detail.clone();
    assert!(b.t.app().ed.set_link(&hop, Some(third.clone())));
    b.t.app().ed.current = first.clone();
    b.t.app().follow_link(&b.source.clone());
    b.t.app().follow_link(&hop);
    assert_eq!(b.t.app().links.back, vec![first.clone(), detail.clone()]);
    // the tab of a page of the trail: the trail ends before it
    crate::chrome::goto_page_for_test(b.t.app(), &detail);
    assert_eq!(b.t.app().ed.current, detail);
    assert_eq!(b.t.app().links.back, vec![first.clone()], "the pages after it left the trail");
    // the tab of the page we came from: nothing to go back to
    crate::chrome::goto_page_for_test(b.t.app(), &first);
    assert!(b.t.app().links.back.is_empty());
    assert!(!b.t.app().can_go_back(), "no Back button for a trail that is empty");
    // another page, not in the trail: the trail is forgotten
    b.t.app().follow_link(&b.source.clone());
    assert_eq!(b.t.app().links.back, vec![first]);
    crate::chrome::goto_page_for_test(b.t.app(), &third);
    assert!(b.t.app().links.back.is_empty(), "a page that was not on the way empties the trail");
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

fn object_rect(t: &mut T, id: &Id) -> egui::Rect {
    let cam = cam(t);
    let bounds = t.app().ed.page().bounds_of(std::slice::from_ref(id)).expect("bounds");
    cam.rect_s(bounds)
}

#[test]
fn the_badge_sits_outside_its_object_keeps_its_size_and_hides_when_the_object_is_tiny() {
    let mut b = board();
    let source = b.source.clone();
    for zoom in [1.0, 0.25, 2.0] {
        let view = b.t.app().ed.page().view;
        b.t.app().set_view(View { zoom, ..view });
        b.t.h.step();
        let rect = badge(&mut b.t, &source);
        assert!((rect.width() - crate::links_ui::BADGE).abs() < 0.01, "the badge changes size with the zoom: {rect:?}");
        let object = object_rect(&mut b.t, &source);
        assert!(!rect.intersects(object), "the badge covers its object at zoom {zoom}: {rect:?} over {object:?}");
        assert!(rect.left() >= object.right() && rect.bottom() <= object.top(), "the badge is not at the top right, outside: {rect:?} vs {object:?}");
    }
    // so small on the screen that the object would be all there is to see: no badge until the zoom makes it larger
    let view = b.t.app().ed.page().view;
    b.t.app().set_view(View { zoom: 0.05, ..view });
    b.t.h.step();
    let cam = cam(&mut b.t);
    assert!(crate::links_ui::badge_rects(b.t.app(), &cam).is_empty(), "a badge on an object of a few pixels");
}

#[test]
fn a_small_linked_object_can_still_be_selected_and_moved() {
    let mut b = board();
    let tiny = b.t.add_rect(900.0, 400.0, 8.0, 8.0);
    assert!(b.t.app().ed.set_link(&tiny, Some(b.detail.clone())));
    b.t.app().sel.clear();
    b.t.h.step();
    b.t.click((904.0, 404.0));
    assert_eq!(b.t.app().ed.current, b.first, "the click on the object followed its link");
    assert_eq!(b.t.app().sel, vec![tiny.clone()], "the object cannot be selected");
    b.t.app().sel.clear();
    b.t.drag((904.0, 404.0), (954.0, 404.0));
    assert_eq!(b.t.app().ed.current, b.first);
    assert!((b.t.frame(&tiny).x - 950.0).abs() < 1.0, "the object cannot be moved: {:?}", b.t.frame(&tiny));
}

#[test]
fn a_press_on_a_resize_handle_is_not_a_press_on_the_badge() {
    let mut b = board();
    let source = b.source.clone();
    b.t.app().sel = vec![source.clone()];
    b.t.h.step();
    let before = b.t.frame(&source);
    // the north-east handle is at the corner: dragging it resizes the object
    b.t.drag((320.0, 150.0), (360.0, 130.0));
    assert_eq!(b.t.app().ed.current, b.first, "dragging the handle opened the page");
    let after = b.t.frame(&source);
    assert!(after.w > before.w + 20.0, "the handle did not resize the object: {before:?} -> {after:?}");
}

#[test]
fn badges_out_of_the_view_are_not_built() {
    let mut b = board();
    let mut far = Vec::new();
    for i in 0..200 {
        let id = b.t.add_rect(5_000.0 + f64::from(i) * 300.0, 6_000.0, 40.0, 40.0);
        far.push(id.clone());
        assert!(b.t.app().ed.set_link(&id, Some(b.detail.clone())));
    }
    b.t.h.step();
    let cam = cam(&mut b.t);
    let badges = crate::links_ui::badge_rects(b.t.app(), &cam);
    assert_eq!(badges.len(), 1, "badges of objects far outside the view were built");
    assert_eq!(badges[0].object, b.source);
}

#[test]
fn a_link_to_the_page_it_is_on_gives_an_inactive_badge() {
    let mut b = board();
    let plain = b.t.objects()[1].id.clone();
    // pasting an object on its own target page gives this (the editor itself refuses to set it)
    let first = b.first.clone();
    b.t.app().ed.update(&plain, |o| o.link = Some(first));
    b.t.h.step();
    let cam = cam(&mut b.t);
    let badge = crate::links_ui::badge_rects(b.t.app(), &cam).into_iter().find(|x| x.object == plain).expect("badge");
    assert!(badge.inactive && !badge.broken, "{badge:?}");
    assert!(b.t.app().link_tooltip(&plain).contains("page it is on"), "{}", b.t.app().link_tooltip(&plain));
    let stack = b.t.app().links.back.len();
    click_badge(&mut b.t, &plain);
    assert_eq!((b.t.app().ed.current.clone(), b.t.app().links.back.len()), (b.first.clone(), stack), "an inactive badge was followed");
    assert!(b.t.app().sel.is_empty(), "an inactive badge selected something");
}

#[test]
fn the_back_stack_is_emptied_when_the_board_is_replaced() {
    let mut b = board();
    b.t.app().follow_link(&b.source.clone());
    assert!(b.t.app().can_go_back());
    b.t.app().import_mermaid("flowchart TD\n  A --> B", true).unwrap();
    b.t.h.step();
    assert!(b.t.app().links.back.is_empty(), "the stack still holds pages of the board that was replaced");
    assert!(!b.t.app().can_go_back());

    let mut b = board();
    let other = std::env::temp_dir().join(format!("inkboard-links-{}.inkboard", Id::new()));
    inkboard_core::serial::save(&Document::new("other"), &other).unwrap();
    b.t.app().follow_link(&b.source.clone());
    b.t.app().open_path(&other);
    std::fs::remove_file(&other).ok();
    assert!(b.t.app().links.back.is_empty(), "opening a file kept the stack");
}
/// An application in a window of the given width (height 800) in the given language, with a long board name that is unsaved, and a page to go back to.
fn sweep_app(width: f32, french: bool) -> T {
    use crate::i18n::{Lang, set_for_thread};
    set_for_thread(french.then_some(Lang::Fr));
    let mut h = egui_kittest::Harness::builder().with_size(vec2(width, 800.0)).build_eframe(|cc| {
        let mut app = crate::app::App::build(cc, None, None, false);
        app.system_image = || None;
        app
    });
    h.step();
    h.step();
    let mut t = T { h };
    t.app().last_autosave = crate::platform::Instant::now() + std::time::Duration::from_hours(24);
    t.app().ed.set_name("A rather long name for a board that is not saved yet");
    let current = t.app().ed.current.clone();
    t.app().links.back.push(current);
    for _ in 0..4 {
        t.h.step();
    }
    t
}

fn card(t: &T, name: &str) -> Option<egui::Rect> {
    t.h.ctx.memory(|m| m.area_rect(egui::Id::new(name)))
}

fn crosses(a: egui::Rect, b: egui::Rect) -> bool {
    let i = a.intersect(b);
    i.width() > 0.5 && i.height() > 0.5
}

#[test]
fn the_back_button_is_visible_and_covers_nothing_at_every_width_in_both_languages() {
    use egui_kittest::kittest::{NodeT, Queryable};
    let mut failures = Vec::new();
    let mut width = 360.0;
    while width <= 1920.0 {
        for french in [false, true] {
            for search_open in [false, true] {
                let mut t = sweep_app(width, french);
                if search_open {
                    t.key_mod(Modifiers::COMMAND, egui::Key::F);
                    for _ in 0..4 {
                        t.h.step();
                    }
                }
                let label = if french { "Retour" } else { "Back" };
                let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(width, 800.0));
                let who = format!("{width} px, {}{}", if french { "fr" } else { "en" }, if search_open { ", search open" } else { "" });
                let Some(back) = card(&t, "back") else {
                    failures.push(format!("{who}: no Back card"));
                    continue;
                };
                if !screen.expand(0.5).contains_rect(back) {
                    failures.push(format!("{who}: Back leaves the window: {back:?}"));
                }
                for other in ["tools", "title", "find_bar"] {
                    if let Some(rect) = card(&t, other)
                        && (other != "find_bar" || search_open)
                        && crosses(back, rect)
                    {
                        failures.push(format!("{who}: Back {back:?} crosses {other} {rect:?}"));
                    }
                }
                // the button itself is on screen and can be pressed
                match t.h.query_by_label(label) {
                    Some(node) => {
                        let b = node.accesskit_node().bounding_box().expect("box");
                        let rect = egui::Rect::from_min_max(egui::pos2(b.x0 as f32, b.y0 as f32), egui::pos2(b.x1 as f32, b.y1 as f32));
                        if !screen.expand(0.5).contains_rect(rect) || !back.expand(0.5).contains_rect(rect) {
                            failures.push(format!("{who}: the button {rect:?} is not inside its card {back:?}"));
                        }
                    }
                    None => failures.push(format!("{who}: no button labelled {label}")),
                }
                crate::i18n::set_for_thread(None);
            }
        }
        width += 20.0;
    }
    crate::i18n::set_for_thread(None);
    assert!(failures.is_empty(), "{} problems, for example:\n{}", failures.len(), failures.iter().take(12).cloned().collect::<Vec<_>>().join("\n"));
}

#[test]
fn clicking_the_back_button_goes_back() {
    use egui_kittest::kittest::Queryable;
    let mut b = board();
    b.t.app().follow_link(&b.source.clone());
    for _ in 0..3 {
        b.t.h.step();
    }
    assert_eq!(b.t.app().ed.current, b.detail);
    b.t.h.get_by_label("Back").click();
    for _ in 0..3 {
        b.t.h.step();
    }
    assert_eq!(b.t.app().ed.current, b.first, "the Back button did not go back");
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
    b.t.h.get_by_label_contains("Link to page").click();
    for _ in 0..3 {
        b.t.h.step();
    }
    b.t.h.get_by_label("Detail").click();
    for _ in 0..3 {
        b.t.h.step();
    }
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

#[test]
fn the_link_menu_targets_the_object_under_the_click_inside_a_group() {
    use egui_kittest::kittest::Queryable;
    let mut b = board();
    let plain = b.t.objects()[1].id.clone();
    let source = b.source.clone();
    b.t.app().ed.group(&[source.clone(), plain.clone()]);
    b.t.h.step();
    let at = b.t.at(560.0, 185.0);
    right_click(&mut b.t, at);
    assert_eq!(b.t.app().sel.len(), 2, "setup: the whole group is selected");
    b.t.h.get_by_label_contains("Link to page").click();
    for _ in 0..3 {
        b.t.h.step();
    }
    b.t.h.get_by_label("Detail").click();
    for _ in 0..3 {
        b.t.h.step();
    }
    assert_eq!(b.t.app().ed.page().get(&plain).unwrap().link, Some(b.detail.clone()), "the object under the click was not linked");
    assert_eq!(b.t.app().ed.page().get(&source).unwrap().link, Some(b.detail.clone()), "the other member lost its link");
}

#[test]
fn page_names_in_the_link_menu_are_not_translated() {
    use crate::i18n::{Lang, set_for_thread};
    use egui_kittest::kittest::Queryable;
    set_for_thread(Some(Lang::Fr));
    let mut b = board();
    let detail = b.detail.clone();
    // a page named like one of the application's own texts
    b.t.app().ed.doc.pages.iter_mut().find(|p| p.id == detail).expect("page").name = "Undo".to_owned();
    let at = b.t.at(560.0, 185.0);
    right_click(&mut b.t, at);
    b.t.h.get_by_label_contains("Lier").click();
    for _ in 0..3 {
        b.t.h.step();
    }
    let found = b.t.h.query_by_label("Undo").is_some();
    set_for_thread(None);
    assert!(found, "the page name was translated or is not in the menu");
}

#[test]
fn other_formats_do_not_carry_the_link() {
    // what docs/PAGE_LINKS.md says: draw.io, Excalidraw and JSON Canvas exports lose the links (they are the same with and without them)
    let mut b = board();
    let linked = b.t.app().ed.doc.clone();
    let mut plain = linked.clone();
    for o in &mut plain.pages[0].objects {
        o.link = None;
    }
    assert_ne!(linked, plain, "setup: the board has a link");
    let m = inkboard_core::ApproxMeasurer;
    let export = |doc: &Document| {
        [
            inkboard_formats::drawio::export(doc, &m),
            inkboard_formats::excalidraw::export(doc, &doc.pages[0], &m),
            inkboard_formats::jsoncanvas::export(&doc.pages[0]).0,
        ]
    };
    let (with_link, without_link) = (export(&linked), export(&plain));
    for (name, (a, b)) in ["draw.io", "Excalidraw", "JSON Canvas"].iter().zip(with_link.iter().zip(&without_link)) {
        assert!(a.len() > 20, "{name}: setup, the export is empty");
        assert_eq!(a, b, "{name} exports the link");
    }
}

fn canvas(t: &mut T) -> egui::Rect {
    t.app().canvas_rect
}

#[test]
fn alt_click_ignores_the_badge_and_selects_what_is_under_it() {
    let mut b = board();
    let source = b.source.clone();
    // another object lies under the badge (the badge is drawn over it)
    let under = b.t.add_rect(322.0, 120.0, 40.0, 40.0);
    b.t.app().sel.clear();
    b.t.h.step();
    let objects_before = b.t.objects().len();
    let at = badge(&mut b.t, &source).center();
    b.t.h.input_mut().modifiers = Modifiers::ALT;
    b.t.mv(at);
    b.t.button(at, true, Modifiers::ALT);
    b.t.button(at, false, Modifiers::ALT);
    b.t.h.input_mut().modifiers = Modifiers::NONE;
    b.t.h.step();
    assert_eq!(b.t.app().ed.current, b.first, "Alt+click followed the link");
    // the object under the badge is selected, and it is not duplicated (Alt on an object normally works on a copy of it)
    assert_eq!(b.t.app().sel, vec![under.clone()], "Alt+click did not select the object under the badge");
    assert_eq!(b.t.objects().len(), objects_before, "Alt+click on a badge duplicated an object");
    assert!(b.t.app().drag.is_none(), "Alt+click on a badge started a gesture");
    // without Alt the same click follows the link
    b.t.app().sel.clear();
    click_badge(&mut b.t, &source);
    assert_eq!(b.t.app().ed.current, b.detail);
}

#[test]
fn a_badge_near_the_top_or_right_edge_folds_into_the_view_without_covering_its_object() {
    let mut b = board();
    let source = b.source.clone();
    for (label, near_top, near_right) in [("top", true, false), ("right", false, true), ("corner", true, true)] {
        let canvas = canvas(&mut b.t);
        // the object (world 200..320 x 150..220) is 10 px from the chosen edge(s) of the canvas
        // (the top edge is hidden behind the tool bar up to x = 1060: the object then sits to the right of it)
        let x = if near_right {
            f64::from(canvas.width()) - 10.0 - 320.0
        } else if near_top {
            780.0
        } else {
            300.0
        };
        let y = if near_top { 10.0 - 150.0 } else { 300.0 };
        b.t.app().set_view(View { x, y, zoom: 1.0 });
        b.t.h.step();
        let rect = badge(&mut b.t, &source);
        let object = object_rect(&mut b.t, &source);
        assert!(canvas.contains_rect(rect), "{label}: the badge leaves the view: {rect:?} in {canvas:?}");
        assert!(!rect.intersects(object), "{label}: the badge covers its object: {rect:?} over {object:?}");
        let at = rect.center();
        b.t.mv(at);
        b.t.button(at, true, Modifiers::NONE);
        b.t.button(at, false, Modifiers::NONE);
        b.t.h.step();
        assert_eq!(b.t.app().ed.current, b.detail, "{label}: the folded badge does not work");
        b.t.app().ed.current = b.first.clone();
        b.t.app().links.back.clear();
        b.t.h.step();
    }
}

#[test]
fn the_badge_of_a_linked_connector_follows_the_connector_bounds() {
    let mut b = board();
    let (a, c) = (b.t.add_rect(600.0, 300.0, 60.0, 40.0), b.t.add_rect(900.0, 500.0, 60.0, 40.0));
    let connector = Object::new(Kind::Connector(Connector::new(End::bound(a), End::bound(c))), Style::default());
    let id = b.t.app().ed.insert(connector);
    assert!(b.t.app().ed.set_link(&id, Some(b.detail.clone())));
    b.t.h.step();
    b.t.h.step();
    let rect = badge(&mut b.t, &id);
    let cam = cam(&mut b.t);
    let page = b.t.app().ed.page().clone();
    let bounds = page.bounds(page.get(&id).unwrap());
    let object = cam.rect_s(bounds);
    assert!((rect.left() - (object.right() + 3.0)).abs() < 0.5 && (rect.bottom() - (object.top() - 3.0)).abs() < 0.5, "{rect:?} vs {object:?}");
}

#[test]
fn the_back_stack_is_emptied_by_a_new_board() {
    // "New board" deletes the safety copy of the data folder: it only runs in a child process whose data folder is a throw-away one
    crate::tests_ui::isolated_in("tests_links", "the_back_stack_is_emptied_by_a_new_board", |_| {
        let mut b = board();
        b.t.app().follow_link(&b.source.clone());
        assert!(b.t.app().can_go_back(), "setup");
        b.t.app().new_document();
        assert!(b.t.app().links.back.is_empty(), "the new board kept the pages of the old one to go back to");
        assert!(!b.t.app().can_go_back());
    });
}

#[test]
fn the_back_stack_is_emptied_by_opening_a_restore_point() {
    let dir = std::env::temp_dir().join(format!("inkboard-links-restore-{}", Id::new()));
    let mut b = board();
    b.t.app().restore.dir = Some(dir.clone());
    b.t.app().create_restore_point();
    let point = inkboard_core::restore::points(&dir, &inkboard_core::restore::board_key(None)).unwrap().remove(0);
    b.t.app().follow_link(&b.source.clone());
    assert!(b.t.app().can_go_back(), "setup");
    b.t.app().open_restore_point(&point);
    std::fs::remove_dir_all(&dir).ok();
    assert!(b.t.app().links.back.is_empty(), "opening a restore point kept the pages to go back to");
}

#[test]
fn the_page_list_of_sixty_pages_scrolls_and_every_page_can_be_reached() {
    use egui_kittest::kittest::Queryable;
    let mut b = board();
    let mut last = b.detail.clone();
    for i in 0..60 {
        last = b.t.app().ed.add_page(&format!("Chapter {i}"));
    }
    b.t.app().ed.current = b.first.clone();
    let plain = b.t.objects()[1].id.clone();
    b.t.h.step();
    let at = b.t.at(560.0, 185.0);
    right_click(&mut b.t, at);
    b.t.h.get_by_label_contains("Link to page").click();
    for _ in 0..3 {
        b.t.h.step();
    }
    let screen_height = b.t.app().canvas_size.1 + 100.0;
    let first = b.t.h.get_by_label("Chapter 0");
    let top = {
        use egui_kittest::kittest::NodeT;
        first.accesskit_node().bounding_box().expect("box").y0 as f32
    };
    assert!(top >= 0.0 && top < screen_height, "the first entry is not on screen");
    // the wheel over the list moves it: the last page becomes reachable
    let over = clickable(&b.t).into_iter().find(|r| (r.height() - 30.0).abs() < 1.0).expect("a list entry").center();
    b.t.mv(over);
    for _ in 0..40 {
        b.t.h.event(egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Line, delta: vec2(0.0, -10.0), modifiers: Modifiers::NONE });
        b.t.h.step();
    }
    b.t.h.get_by_label("Chapter 59").click();
    for _ in 0..3 {
        b.t.h.step();
    }
    assert_eq!(b.t.app().ed.page().get(&plain).unwrap().link, Some(last), "the last page of the list cannot be chosen");
}

/* ------------------------------------------------ a guest that announces protocol 7 */

struct FakeNet(inkboard_session::sim::SimNet);

impl crate::session_host::SessionNet for FakeNet {
    fn start(&mut self) -> Result<(Box<dyn crate::session_host::HostTransport>, crate::session_host::HostAddress), String> {
        Ok((Box::new(self.0.transport("host")), crate::session_host::HostAddress { host: "host".to_owned(), relays: Vec::new() }))
    }
}

/// A guest of the shared session whose first message says it speaks protocol 7 (an older build).
struct OldGuest {
    client: inkboard_session::Client,
    conn: Option<inkboard_session::sim::SimConn>,
    chan: inkboard_session::crypto::SecureChannel,
    transport: inkboard_session::sim::SimTransport,
}

impl OldGuest {
    fn new(net: &inkboard_session::sim::SimNet, ticket: &inkboard_session::crypto::Ticket) -> Self {
        use inkboard_session::crypto::{FrameCipher, SecureChannel, SeededEntropy, Side, join_proof};
        let cfg = inkboard_session::ClientConfig::new("Old", ticket.role, join_proof(&ticket.key, "Old", ticket.role));
        let chan =
            SecureChannel::new(FrameCipher::new(&ticket.key, Side::Guest), Box::new(inkboard_session::JsonCodec), Box::new(SeededEntropy::new(7)), 1 << 22);
        Self { client: inkboard_session::Client::new(cfg), conn: None, chan, transport: net.transport("guest-old") }
    }

    fn connect(&mut self) {
        use inkboard_session::transport::Transport;
        self.conn = Some(self.transport.connect("host").unwrap());
        self.client.connect(0);
    }

    fn pump(&mut self) {
        use inkboard_session::proto::Message;
        use inkboard_session::transport::Connection;
        if let Some(conn) = self.conn.as_mut() {
            while let Some(frame) = conn.recv() {
                if let Ok(msg) = self.chan.open(&frame) {
                    let _ = self.client.handle(msg, 0);
                }
            }
        }
        self.client.tick(0);
        for message in self.client.take_outbox() {
            let message = match message {
                Message::Hello(mut hello) => {
                    hello.proto = 7;
                    Message::Hello(hello)
                }
                other => other,
            };
            if let (Some(conn), Ok(frame)) = (self.conn.as_mut(), self.chan.seal(&message)) {
                let _ = conn.send(&frame);
            }
        }
    }
}

#[test]
fn a_guest_announcing_protocol_7_gets_the_board_cannot_change_it_and_a_link_stays_linked() {
    use inkboard_session::proto::Role;
    use inkboard_session::sim::{NetConfig, SimNet};
    let net = SimNet::new(11, NetConfig::ideal());
    let mut b = board();
    b.t.app().share.net = Some(Box::new(FakeNet(net.clone())));
    crate::share_ui::start(b.t.app());
    assert!(b.t.app().share.is_running(), "setup: the session did not start");
    let ticket = {
        let app = b.t.app();
        let addr = app.share.addr.clone().unwrap();
        inkboard_session::crypto::Link::parse(&app.share.host.as_ref().unwrap().link(Role::Edit, &addr).unwrap()).unwrap().ticket
    };
    let mut guest = OldGuest::new(&net, &ticket);
    guest.connect();
    let round = |t: &mut T, g: &mut OldGuest, n: usize| {
        for _ in 0..n {
            t.h.step();
            g.pump();
        }
    };
    round(&mut b.t, &mut guest, 4);
    let request = b.t.app().share.host.as_ref().unwrap().pending().first().expect("the old guest knocks").request;
    // the host says yes to an editor: the older protocol still only gets to look
    b.t.app().share.host.as_mut().unwrap().accept(request, Role::Edit);
    round(&mut b.t, &mut guest, 8);
    assert!(guest.client.is_live(), "the guest of protocol 7 was not admitted");
    assert_eq!(guest.client.role(), Role::View, "a guest of protocol 7 must be read-only");
    // it received the board, with the linked object
    assert_eq!(guest.client.doc().pages.len(), b.t.app().ed.doc.pages.len(), "the guest did not receive the pages");
    assert!(guest.client.doc().pages[0].get(&b.source).is_some(), "the guest did not receive the linked object");

    // it tries to change the board (here: to put the linked object back without its link): the host refuses and keeps the link
    let host_before = b.t.app().ed.doc.clone();
    let mut copy = guest.client.doc().pages[0].get(&b.source).unwrap().clone();
    copy.link = None;
    let first = b.first.clone();
    let sent = guest.client.edit(vec![inkboard_session::WireOp::Put { page: first, object: Box::new(copy) }], 0);
    round(&mut b.t, &mut guest, 8);
    let kept = b.t.app().ed.doc.pages[0].get(&b.source).expect("the object is still on the host").link.clone();
    assert_eq!(kept, Some(b.detail.clone()), "the guest of protocol 7 removed the link on the host (edit accepted: {sent:?})");
    assert_eq!(b.t.app().ed.doc.pages, host_before.pages, "the host's board changed");
}

/* ------------------------------------------------ zooming into a link */

/// A page whose only object is a big shape linked to "Detail", with the option on. Page 1 is shown, zoomed so that the shape covers a
/// bit less than the window.
fn zoom_board() -> (Board, Id) {
    let mut b = board();
    let big = b.t.add_rect(0.0, 0.0, 600.0, 400.0);
    assert!(b.t.app().ed.set_link(&big, Some(b.detail.clone())));
    b.t.app().links.zoom_into = true;
    let rect = b.t.app().canvas_rect;
    b.t.app().set_view(View { x: f64::from(rect.width()) / 2.0 - 300.0, y: f64::from(rect.height()) / 2.0 - 200.0, zoom: 1.0 });
    b.t.app().sel.clear();
    b.t.h.step();
    (b, big)
}

fn set_raw_link(t: &mut T, object: &Id, target: Id) {
    let page = t.app().ed.doc.pages.iter_mut().find(|p| p.get(object).is_some()).expect("the page");
    page.objects.iter_mut().find(|o| o.id == *object).expect("the object").link = Some(target);
}

fn centre(t: &mut T) -> egui::Pos2 {
    t.app().canvas_rect.center()
}

fn gesture(t: &mut T, zoom_in: bool, now: f64) {
    let (cam, at) = (cam(t), centre(t));
    crate::links_ui::zoom_gesture(t.app(), &cam, at, zoom_in, now);
}

fn zoom_to(t: &mut T, zoom: f64) {
    let (rect, v) = (t.app().canvas_rect, t.app().ed.page().view);
    let (c, z) = (rect.center() - rect.min, zoom / v.zoom);
    t.app().set_view(View { x: f64::from(c.x) - (f64::from(c.x) - v.x) * z, y: f64::from(c.y) - (f64::from(c.y) - v.y) * z, zoom });
}

#[test]
fn the_option_is_off_by_default_and_zooming_in_then_does_nothing() {
    let (mut b, _) = zoom_board();
    b.t.app().links.zoom_into = false;
    assert!(!crate::links_ui::Links::default().zoom_into);
    zoom_to(&mut b.t, 2.0);
    gesture(&mut b.t, true, 10.0);
    assert_eq!(b.t.app().ed.current, b.first);
}

#[test]
fn zooming_in_on_a_linked_object_that_fills_the_window_opens_its_page_and_zooming_out_comes_back() {
    let (mut b, _) = zoom_board();
    let before = all_objects(&mut b.t);
    let depth = b.t.app().ed.can_undo();
    // not yet covering enough: nothing
    zoom_to(&mut b.t, 1.0);
    gesture(&mut b.t, true, 10.0);
    assert_eq!(b.t.app().ed.current, b.first, "a small object does not open");
    zoom_to(&mut b.t, 2.0);
    gesture(&mut b.t, true, 10.1);
    assert_eq!(b.t.app().ed.current, b.detail, "it fills the window now");
    assert_eq!(b.t.app().links.back, vec![b.first.clone()]);
    assert_eq!(all_objects(&mut b.t), before, "the document is untouched");
    assert_eq!(b.t.app().ed.can_undo(), depth, "and no undo step was made");
    let arrival = b.t.app().ed.page().view.zoom;
    // the same gesture goes on: nothing happens, in either direction
    gesture(&mut b.t, true, 10.2);
    zoom_to(&mut b.t, arrival * 0.5);
    gesture(&mut b.t, false, 10.3);
    assert_eq!(b.t.app().ed.current, b.detail, "no oscillation inside one gesture");
    // a new gesture (after a pause) that zooms out below the arrival level goes back
    gesture(&mut b.t, false, 11.0);
    assert_eq!(b.t.app().ed.current, b.first);
    assert!(b.t.app().links.back.is_empty());
}

#[test]
fn zooming_out_above_the_arrival_level_stays_on_the_page() {
    let (mut b, _) = zoom_board();
    zoom_to(&mut b.t, 2.0);
    gesture(&mut b.t, true, 10.0);
    let arrival = b.t.app().ed.page().view.zoom;
    zoom_to(&mut b.t, arrival * 1.5);
    gesture(&mut b.t, false, 11.0);
    assert_eq!(b.t.app().ed.current, b.detail);
    zoom_to(&mut b.t, arrival * 0.95);
    gesture(&mut b.t, false, 12.0);
    assert_eq!(b.t.app().ed.current, b.detail, "a small step out is not enough");
}

#[test]
fn it_never_triggers_during_a_presentation_a_text_edit_a_drag_a_following_or_a_fit() {
    type Setup = fn(&mut T);
    let cases: [(&str, Setup); 5] = [
        ("presentation", |t| t.app().presenting = true),
        ("text editing", |t| {
            let id = t.app().ed.page().objects[0].id.clone();
            t.app().start_editing(&id, None);
        }),
        ("gesture in progress", |t| {
            let view = t.app().ed.page().view;
            t.app().drag = Some(crate::tools::Drag::Pan { from: egui::pos2(0.0, 0.0), view });
        }),
        ("following somebody", |t| t.app().agent.remote.following = Some(1)),
        ("automatic fit", |t| t.app().fit_pending = true),
    ];
    for (name, setup) in cases {
        let (mut b, _) = zoom_board();
        zoom_to(&mut b.t, 2.0);
        setup(&mut b.t);
        gesture(&mut b.t, true, 10.0);
        assert_eq!(b.t.app().ed.current, b.first, "{name}");
        assert!(b.t.app().links.back.is_empty(), "{name}");
    }
}

#[test]
fn broken_and_self_links_do_nothing() {
    let (mut b, big) = zoom_board();
    zoom_to(&mut b.t, 2.0);
    let first = b.first.clone();
    set_raw_link(&mut b.t, &big, first.clone());
    gesture(&mut b.t, true, 10.0);
    assert_eq!(b.t.app().ed.current, first, "a link to the page it is on");
    set_raw_link(&mut b.t, &big, Id("gone".into()));
    gesture(&mut b.t, true, 20.0);
    assert_eq!(b.t.app().ed.current, first, "a link to a page that does not exist");
}

#[test]
fn a_search_jump_or_a_click_on_the_badge_never_arms_a_zoom_back() {
    let (mut b, big) = zoom_board();
    click_badge(&mut b.t, &big);
    assert_eq!(b.t.app().ed.current, b.detail);
    let z = b.t.app().ed.page().view.zoom;
    zoom_to(&mut b.t, z * 0.3);
    gesture(&mut b.t, false, 50.0);
    assert_eq!(b.t.app().ed.current, b.detail, "only a zoom jump comes back by zooming out");
}

#[test]
fn only_objects_with_a_frame_open_a_page_not_arrows_or_strokes() {
    let (mut b, _) = zoom_board();
    // a linked arrow and a linked stroke that cover the window: nothing
    let (x, y) = {
        let ids: Vec<Id> = b.t.app().ed.page().objects.iter().map(|o| o.id.clone()).collect();
        (ids[0].clone(), ids[1].clone())
    };
    let arrow = b.t.app().ed.connect(&x, &y);
    let stroke = b.t.app().ed.insert(Object::new_pen(vec![Pt::new(-2000.0, -2000.0), Pt::new(4000.0, 4000.0)], false, Style::default()));
    let detail = b.detail.clone();
    set_raw_link(&mut b.t, &arrow, detail.clone());
    set_raw_link(&mut b.t, &stroke, detail);
    let big = b.t.app().ed.page().objects.iter().find(|o| o.link.is_some() && matches!(o.kind, Kind::Box(_)) && o.id != x).map(|o| o.id.clone());
    if let Some(big) = big {
        b.t.app().ed.update(&big, |o| o.link = None);
    }
    b.t.app().ed.update(&x, |o| o.link = None);
    zoom_to(&mut b.t, 2.0);
    gesture(&mut b.t, true, 10.0);
    assert_eq!(b.t.app().ed.current, b.first, "an arrow or a stroke opened a page");
}

#[test]
fn the_pause_that_re_arms_is_counted_from_the_first_frame_shown_after_the_jump() {
    let (mut b, _) = zoom_board();
    zoom_to(&mut b.t, 2.0);
    gesture(&mut b.t, true, 10.0);
    assert_eq!(b.t.app().ed.current, b.detail);
    let arrival = b.t.app().ed.page().view.zoom;
    zoom_to(&mut b.t, arrival * 0.5);
    // the page was only drawn at 10.6: the pause starts there, so 10.8 is still the same gesture
    crate::links_ui::frame_shown(b.t.app(), 10.6);
    gesture(&mut b.t, false, 10.8);
    assert_eq!(b.t.app().ed.current, b.detail, "re-armed too early");
    // a pause after the frame, and then a new gesture
    gesture(&mut b.t, false, 11.5);
    assert_eq!(b.t.app().ed.current, b.first);
}
#[test]
fn the_wheel_does_it_end_to_end() {
    let (mut b, _) = zoom_board();
    let at = centre(&mut b.t);
    b.t.mv(at);
    for _ in 0..12 {
        b.t.h.event(egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: vec2(0.0, 120.0), modifiers: Modifiers::NONE });
        b.t.h.step();
        if b.t.app().ed.current == b.detail {
            break;
        }
    }
    assert_eq!(b.t.app().ed.current, b.detail);
}

#[test]
fn a_pinch_and_ctrl_wheel_do_it_end_to_end_both_ways() {
    for ctrl_wheel in [false, true] {
        let (mut b, _) = zoom_board();
        let at = centre(&mut b.t);
        b.t.mv(at);
        let ctrl = Modifiers { ctrl: true, command: true, ..Modifiers::NONE };
        let step = |b: &mut Board, grow: bool| {
            if ctrl_wheel {
                b.t.h.event(egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: vec2(0.0, if grow { 120.0 } else { -120.0 }),
                    modifiers: ctrl,
                });
            } else {
                b.t.h.event(egui::Event::Zoom(if grow { 1.15 } else { 1.0 / 1.15 }));
            }
            b.t.h.step();
        };
        for _ in 0..40 {
            step(&mut b, true);
            if b.t.app().ed.current == b.detail {
                break;
            }
        }
        assert_eq!(b.t.app().ed.current, b.detail, "zooming in (ctrl wheel: {ctrl_wheel}) opened the page");
        assert_eq!(b.t.app().links.back, vec![b.first.clone()]);
        // a pause, then a new gesture the other way
        for _ in 0..60 {
            b.t.h.step();
        }
        for _ in 0..60 {
            step(&mut b, false);
            if b.t.app().ed.current == b.first {
                break;
            }
        }
        assert_eq!(b.t.app().ed.current, b.first, "zooming out (ctrl wheel: {ctrl_wheel}) came back");
    }
}

/// The entries that ask for an address end with an ellipsis, as the other entries that open a box do (the context menu cannot be
/// opened by the test harness, so the sources are read: the key used by the menu, and the French text that answers it).
#[test]
fn the_entries_that_ask_for_an_address_end_with_an_ellipsis_in_both_languages() {
    let (menu, table) = (include_str!("chrome.rs"), include_str!("i18n_fr.rs"));
    for key in ["Link to a web address", "Edit the web address"] {
        let quoted = format!("\"{key}");
        let at = menu.find(&quoted).unwrap_or_else(|| panic!("{key}: in the menu")) + quoted.len();
        assert_eq!(menu[at..].chars().next(), Some('\u{2026}'), "{key}: the menu key ends with an ellipsis");
        let entry = format!("(\"{key}\u{2026}\", \"");
        let at = table.find(&entry).unwrap_or_else(|| panic!("{key}: the French table has the key")) + entry.len();
        let french = &table[at..at + table[at..].find('"').unwrap()];
        assert!(french.ends_with('\u{2026}'), "{key}: the French text ends with an ellipsis: {french}");
    }
}

/* ------------------------------------------------ deep zoom: the hand-over */

/// Where the point `q` of page `page` is on the screen, for the view that page has now.
fn on_screen(t: &mut T, q: Pt) -> egui::Pos2 {
    let (c, v) = (t.app().canvas_rect.min, t.app().ed.page().view);
    egui::pos2(c.x + (v.x + v.zoom * q.x) as f32, c.y + (v.y + v.zoom * q.y) as f32)
}

/// The geometry of the link that leads from `from` to `to` (the first linked object of `from`).
fn link_to(t: &mut T, from: &Id, to: &Id) -> crate::deep_zoom::Link {
    let doc = &t.app().ed.doc;
    // the largest one: it is the one that covers the window
    let object = doc
        .page(from)
        .unwrap()
        .objects
        .iter()
        .filter(|o| o.link.as_ref() == Some(to))
        .filter_map(Object::frame)
        .max_by(|a, b| (a.w * a.h).total_cmp(&(b.w * b.h)))
        .expect("a linked object");
    crate::deep_zoom::Link::new(object, doc.page(to).unwrap().content_bounds())
}

/// A point of the page `to` that is easy to follow: the middle of what it holds.
fn landmark(t: &mut T, to: &Id) -> Pt {
    let c = t.app().ed.doc.page(to).unwrap().content_bounds().unwrap();
    Pt::new(c.x + c.w / 2.0, c.y + c.h / 2.0)
}

fn distance(a: egui::Pos2, b: egui::Pos2) -> f32 {
    (a - b).length()
}

#[test]
fn the_hand_over_to_the_linked_page_leaves_every_point_of_the_screen_where_it_was() {
    let (mut b, _) = zoom_board();
    zoom_to(&mut b.t, 2.0);
    let link = link_to(&mut b.t, &b.first.clone(), &b.detail.clone());
    let q = landmark(&mut b.t, &b.detail.clone());
    let outer = b.t.app().ed.page().view;
    let rect = b.t.app().canvas_rect.min;
    let before = egui::pos2(rect.x + (outer.x + outer.zoom * link.outer_point(q).x) as f32, rect.y + (outer.y + outer.zoom * link.outer_point(q).y) as f32);
    gesture(&mut b.t, true, 10.0);
    assert_eq!(b.t.app().ed.current, b.detail, "the page opened");
    let after = on_screen(&mut b.t, q);
    assert!(distance(before, after) < 0.5, "the landmark was at {before:?} and is at {after:?}");
    assert!(b.t.app().links.transition_for_test().is_none(), "no fade: the picture does not change");
}

#[test]
fn a_progressive_zoom_from_one_to_eight_opens_the_page_without_a_jump_and_zooming_out_goes_back_the_same_way() {
    let (mut b, _) = zoom_board();
    let (first, detail) = (b.first.clone(), b.detail.clone());
    let link = link_to(&mut b.t, &first, &detail);
    let q = landmark(&mut b.t, &detail);
    let mut now = 10.0;
    let mut z: f64 = 1.0;
    let mut jumped = false;
    while z < 8.0 {
        z *= 1.04;
        now += 0.016;
        zoom_to(&mut b.t, z.min(8.0));
        let outer = b.t.app().ed.page().view;
        let rect = b.t.app().canvas_rect.min;
        let expected =
            egui::pos2(rect.x + (outer.x + outer.zoom * link.outer_point(q).x) as f32, rect.y + (outer.y + outer.zoom * link.outer_point(q).y) as f32);
        let was = b.t.app().ed.current.clone();
        gesture(&mut b.t, true, now);
        if was == first && b.t.app().ed.current == detail {
            jumped = true;
            let after = on_screen(&mut b.t, q);
            assert!(distance(expected, after) < 0.5, "at zoom {z}: the landmark was at {expected:?} and is at {after:?}");
        }
        if jumped {
            break;
        }
    }
    assert!(jumped, "the page opened before 8x");
    // zooming out after a pause goes back, with the same continuity
    let inner_zoom = b.t.app().ed.page().view.zoom;
    zoom_to(&mut b.t, inner_zoom * 0.8);
    let seen = on_screen(&mut b.t, q);
    gesture(&mut b.t, false, now + 1.0);
    assert_eq!(b.t.app().ed.current, first, "zooming out went back");
    let outer = b.t.app().ed.page().view;
    let rect = b.t.app().canvas_rect.min;
    let back = egui::pos2(rect.x + (outer.x + outer.zoom * link.outer_point(q).x) as f32, rect.y + (outer.y + outer.zoom * link.outer_point(q).y) as f32);
    assert!(distance(seen, back) < 0.5, "the landmark was at {seen:?} and is at {back:?}");
}

#[test]
fn two_levels_in_a_row_are_each_continuous_and_nothing_goes_back_and_forth() {
    let (mut b, big) = zoom_board();
    let (first, second) = (b.first.clone(), b.detail.clone());
    // the second page holds a big shape linked to a third page
    let third = b.t.app().ed.add_page("Third");
    b.t.add_rect(20.0, 20.0, 100.0, 60.0);
    b.t.app().ed.current = second.clone();
    let door = b.t.add_rect(0.0, 0.0, 600.0, 400.0);
    set_raw_link(&mut b.t, &door, third.clone());
    b.t.app().ed.current = first.clone();
    let _ = big;
    let mut now = 10.0;
    let mut z: f64 = 1.0;
    let mut trail = vec![first.clone()];
    while z < 8.0 && b.t.app().ed.current != third {
        z *= 1.05;
        now += 0.5;
        let here = b.t.app().ed.current.clone();
        if here == first {
            zoom_to(&mut b.t, z);
        } else {
            // keep zooming on the page that is open: a pause between gestures re-arms the hand-over
            let v = b.t.app().ed.page().view.zoom;
            zoom_to(&mut b.t, (v * 1.1).min(8.0));
        }
        let before = b.t.app().ed.current.clone();
        let (outer, rect) = (b.t.app().ed.page().view, b.t.app().canvas_rect.min);
        let target = b.t.app().ed.doc.page(&before).unwrap().objects.iter().find_map(|o| o.link.clone());
        gesture(&mut b.t, true, now);
        let now_on = b.t.app().ed.current.clone();
        if now_on != before {
            trail.push(now_on.clone());
            let link = link_to(&mut b.t, &before, &now_on);
            let q = landmark(&mut b.t, &now_on);
            let expected =
                egui::pos2(rect.x + (outer.x + outer.zoom * link.outer_point(q).x) as f32, rect.y + (outer.y + outer.zoom * link.outer_point(q).y) as f32);
            let after = on_screen(&mut b.t, q);
            assert!(distance(expected, after) < 0.5, "{before:?} to {now_on:?}: {expected:?} against {after:?}");
            let _ = target;
        }
    }
    assert_eq!(trail, vec![first, second, third], "the pages opened one after the other");
}

#[test]
fn the_hand_over_works_in_read_only_mode_and_changes_no_document() {
    let (mut b, _) = zoom_board();
    b.t.app().ed.set_read_only(true);
    let before = all_objects(&mut b.t);
    zoom_to(&mut b.t, 2.0);
    gesture(&mut b.t, true, 10.0);
    assert_eq!(b.t.app().ed.current, b.detail);
    assert_eq!(all_objects(&mut b.t), before);
}

#[test]
fn the_back_button_still_returns_after_a_hand_over() {
    let (mut b, _) = zoom_board();
    zoom_to(&mut b.t, 2.0);
    gesture(&mut b.t, true, 10.0);
    assert!(b.t.app().can_go_back());
    b.t.app().link_back();
    assert_eq!(b.t.app().ed.current, b.first);
}

#[test]
fn a_turned_object_still_opens_its_page_with_the_old_fade() {
    let (mut b, big) = zoom_board();
    b.t.app().ed.doc.pages[0].objects.iter_mut().find(|o| o.id == big).unwrap().kind = {
        let mut kind = b.t.app().ed.doc.pages[0].objects.iter().find(|o| o.id == big).unwrap().kind.clone();
        if let Kind::Box(x) = &mut kind {
            x.frame.angle = 0.0001;
        }
        kind
    };
    zoom_to(&mut b.t, 2.0);
    gesture(&mut b.t, true, 10.0);
    assert_eq!(b.t.app().ed.current, b.detail, "a turned object is followed as before");
    assert!(b.t.app().links.transition_for_test().is_some(), "with the fade, since no view can match");
}

/* ------------------------------------------------ deep zoom: going back through several levels */

/// Pages one, two and three in a chain: a big shape of each leads to the next. Page one is shown, zoomed in on its shape.
fn chain() -> (Board, Id) {
    let (mut b, _) = zoom_board();
    let (first, second) = (b.first.clone(), b.detail.clone());
    let third = b.t.app().ed.add_page("Third");
    b.t.add_rect(20.0, 20.0, 100.0, 60.0);
    b.t.app().ed.current = second.clone();
    let door = b.t.add_rect(0.0, 0.0, 600.0, 400.0);
    set_raw_link(&mut b.t, &door, third.clone());
    b.t.app().ed.current = first;
    (b, third)
}

/// Zooms in, one gesture after the other, until `page` is the current one. Returns the time reached.
fn forward_to(b: &mut Board, page: &Id, mut now: f64) -> f64 {
    let mut guard = 0;
    while b.t.app().ed.current != *page && guard < 60 {
        guard += 1;
        now += 0.5;
        let v = b.t.app().ed.page().view.zoom;
        zoom_to(&mut b.t, (v * 1.25).min(8.0));
        gesture(&mut b.t, true, now);
    }
    assert_eq!(b.t.app().ed.current, *page, "zooming in reached the page");
    now
}

/// One zoom out gesture below the arrival level, after a pause; the landmark of the page left must not move.
fn out_once(b: &mut Board, now: f64) -> f64 {
    let from = b.t.app().ed.current.clone();
    let v = b.t.app().ed.page().view.zoom;
    zoom_to(&mut b.t, v * 0.7);
    let q = landmark(&mut b.t, &from);
    let seen = on_screen(&mut b.t, q);
    gesture(&mut b.t, false, now + 1.0);
    let to = b.t.app().ed.current.clone();
    assert_ne!(to, from, "zooming out left the page");
    let link = link_to(&mut b.t, &to, &from);
    let (outer, rect) = (b.t.app().ed.page().view, b.t.app().canvas_rect.min);
    let back = egui::pos2(rect.x + (outer.x + outer.zoom * link.outer_point(q).x) as f32, rect.y + (outer.y + outer.zoom * link.outer_point(q).y) as f32);
    assert!(distance(seen, back) < 0.5, "the landmark was at {seen:?} and is at {back:?}");
    now + 1.0
}

#[test]
fn zooming_out_goes_back_level_by_level_to_the_first_page() {
    let (mut b, third) = chain();
    let (first, second) = (b.first.clone(), b.detail.clone());
    let now = forward_to(&mut b, &third, 10.0);
    let now = out_once(&mut b, now);
    assert_eq!(b.t.app().ed.current, second, "three to two");
    let _ = out_once(&mut b, now);
    assert_eq!(b.t.app().ed.current, first, "two to one, without the button");
    assert!(b.t.app().links.back.is_empty());
}

#[test]
fn the_back_button_after_a_deep_zoom_leaves_no_ghost_to_go_back_to() {
    let (mut b, third) = chain();
    let second = b.detail.clone();
    let now = forward_to(&mut b, &third, 10.0);
    b.t.app().link_back();
    assert_eq!(b.t.app().ed.current, second);
    // zooming out on page two no longer goes anywhere by itself: the button took what the zoom had stacked
    let v = b.t.app().ed.page().view.zoom;
    zoom_to(&mut b.t, v * 0.5);
    gesture(&mut b.t, false, now + 1.0);
    assert_eq!(b.t.app().ed.current, second, "no page comes back by itself");
}

#[test]
fn a_tab_clicked_in_the_middle_of_the_chain_leaves_nothing_inconsistent() {
    let (mut b, third) = chain();
    let (first, second) = (b.first.clone(), b.detail.clone());
    let now = forward_to(&mut b, &second, 10.0);
    // the tab of page three
    crate::chrome::goto_page_for_test(b.t.app(), &third);
    let v = b.t.app().ed.page().view.zoom;
    zoom_to(&mut b.t, v * 0.5);
    gesture(&mut b.t, false, now + 1.0);
    assert_eq!(b.t.app().ed.current, third, "zooming out does not leave a page that was not opened by zooming");
    // and back on page two, by the tab, nothing is stacked either
    crate::chrome::goto_page_for_test(b.t.app(), &second);
    let v = b.t.app().ed.page().view.zoom;
    zoom_to(&mut b.t, v * 0.3);
    gesture(&mut b.t, false, now + 3.0);
    assert_eq!(b.t.app().ed.current, second);
    let _ = first;
}

#[test]
fn a_page_deleted_in_the_chain_ends_the_way_back_without_a_crash() {
    let (mut b, third) = chain();
    let (first, second) = (b.first.clone(), b.detail.clone());
    let now = forward_to(&mut b, &third, 10.0);
    b.t.app().ed.remove_page(&first);
    let _ = out_once_allow_stop(&mut b, now);
    let current = b.t.app().ed.current.clone();
    assert!(b.t.app().ed.doc.page(&current).is_some(), "the current page exists");
    let _ = second;
}

fn out_once_allow_stop(b: &mut Board, now: f64) -> f64 {
    let v = b.t.app().ed.page().view.zoom;
    zoom_to(&mut b.t, v * 0.5);
    gesture(&mut b.t, false, now + 1.0);
    let v = b.t.app().ed.page().view.zoom;
    zoom_to(&mut b.t, v * 0.5);
    gesture(&mut b.t, false, now + 2.0);
    now + 2.0
}
