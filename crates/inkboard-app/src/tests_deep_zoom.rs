//! Deep zoom, the preview: a linked object that is large on the screen shows the page it leads to inside itself. It is painting only.
//! Every test keeps off the user's data folder (`last_autosave` is pushed away).

use crate::app::App;
use crate::tests::T;
use eframe::egui::{self, Rect, pos2, vec2};
use egui_kittest::Harness;
use inkboard_core::*;
use std::time::Duration;

fn harness() -> T {
    let mut h = Harness::builder().with_size(vec2(1300.0, 850.0)).build_eframe(|cc| {
        let mut app = App::build(cc, None, None, false);
        app.system_image = || None;
        app.last_autosave = crate::platform::Instant::now() + Duration::from_hours(24);
        app
    });
    h.step();
    h.step();
    T { h }
}

fn settle(t: &mut T) {
    for _ in 0..4 {
        t.h.step();
    }
}

fn marker(x: f64, y: f64, w: f64, h: f64, color: Color) -> Object {
    Object::new_box(BoxGeom::Rect, Frame::new(x, y, w, h), Style { fill: Some(color), width: 0.0, ..Style::default() }, Label::default())
}

const RED: Color = Color::Rgb(255, 0, 0);

/// A document of pages named by their position; `links[i]` is the page the big object of page `i` leads to, and page `i` holds a marker
/// that is red on the page that is looked at last.
fn document(links: &[Option<usize>], object: Frame) -> Document {
    let mut doc = Document::new("deep");
    while doc.pages.len() < links.len() {
        doc.pages.push(Page::new(&format!("Page {}", doc.pages.len() + 1)));
    }
    let ids: Vec<Id> = doc.pages.iter().map(|p| p.id.clone()).collect();
    for (i, link) in links.iter().enumerate() {
        doc.pages[i].objects.push(marker(0.0, 0.0, 40.0, 40.0, RED));
        doc.pages[i].objects.push(marker(600.0, 400.0, 40.0, 40.0, Color::Rgb(0, 0, 255)));
        if let Some(to) = link {
            let mut o = Object::new_box(BoxGeom::Rect, object, Style { fill: Some(Color::Rgb(255, 255, 255)), ..Style::default() }, Label::default());
            o.link = Some(ids[*to].clone());
            doc.pages[i].objects.push(o);
        }
    }
    doc
}

/// The id of the linked object of page `i`.
fn linked(t: &mut T, i: usize) -> Id {
    t.app().ed.doc.pages[i].objects.iter().find(|o| o.link.is_some()).map(|o| o.id.clone()).expect("a linked object")
}

/// Whether this machine can draw the frames of a test into pixels: a machine with no graphics adapter (a plain CI runner) cannot, and the
/// tests that read pixels are skipped there (the visual workflow and the other systems run them).
fn can_render() -> bool {
    static OK: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *OK.get_or_init(|| {
        let mut t = harness();
        let ok = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| t.h.render().is_ok())).unwrap_or(false);
        if !ok {
            eprintln!("SKIPPED the tests that read pixels: no graphics adapter");
        }
        ok
    })
}

fn open(doc: Document, view: View) -> T {
    let mut t = harness();
    t.app().ed.reset(doc);
    t.app().fit_pending = false;
    t.app().links.zoom_into = true;
    t.app().set_view(view);
    settle(&mut t);
    t
}

/// Red pixels inside the screen rectangle of the object of the current page.
fn red_inside(t: &mut T, frame: Frame) -> usize {
    let image = t.h.render().expect("render");
    let (c, v) = (t.app().canvas_rect.min, t.app().ed.page().view);
    let x0 = (c.x + (v.x + frame.x * v.zoom) as f32).max(0.0) as u32;
    let y0 = (c.y + (v.y + frame.y * v.zoom) as f32).max(0.0) as u32;
    let (x1, y1) = (((x0 as f64 + frame.w * v.zoom) as u32).min(image.width()), ((y0 as f64 + frame.h * v.zoom) as u32).min(image.height()));
    let mut n = 0;
    for y in y0..y1 {
        for x in x0..x1 {
            let p = image.get_pixel(x, y).0;
            if p[0] > 200 && p[1] < 60 && p[2] < 60 {
                n += 1;
            }
        }
    }
    n
}

const BIG: Frame = Frame::new(100.0, 100.0, 900.0, 500.0);

#[test]
fn the_window_share_and_width_decide_and_the_decision_has_a_margin() {
    let window = Rect::from_min_size(pos2(0.0, 0.0), vec2(1000.0, 800.0));
    let object = |w: f32, h: f32| Rect::from_min_size(pos2(10.0, 10.0), vec2(w, h));
    // 25 % of 800 000 is 200 000: 500 x 400 reaches it, 480 x 400 does not
    assert!(crate::deep_zoom::wants_preview(object(500.0, 400.0), window, false));
    assert!(!crate::deep_zoom::wants_preview(object(480.0, 400.0), window, false));
    // once shown, it stays down to 18 % (144 000): 400 x 400 is 160 000
    assert!(crate::deep_zoom::wants_preview(object(400.0, 400.0), window, true));
    assert!(!crate::deep_zoom::wants_preview(object(350.0, 400.0), window, true));
    // a tall thin object covers the share and is still too narrow
    assert!(!crate::deep_zoom::wants_preview(object(150.0, 1400.0), window, false));
    // an object that is not in the window covers nothing
    assert!(!crate::deep_zoom::wants_preview(Rect::from_min_size(pos2(5000.0, 5000.0), vec2(900.0, 900.0)), window, false));
}

#[test]
fn a_large_linked_object_shows_its_page_and_a_small_one_does_not() {
    if !can_render() {
        return;
    }
    let doc = document(&[Some(1), None], BIG);
    let mut t = open(doc, View { x: 100.0, y: 100.0, zoom: 1.0 });
    let id = linked(&mut t, 0);
    assert_eq!(t.app().links.shown_previews(), vec![id.clone()], "an object that covers 40 % of the window shows its page");
    assert!(red_inside(&mut t, BIG) > 50, "the marker of the linked page is seen inside the object");
    // zoomed out until it covers little
    t.app().set_view(View { x: 100.0, y: 100.0, zoom: 0.3 });
    settle(&mut t);
    assert!(t.app().links.shown_previews().is_empty());
    assert_eq!(red_inside(&mut t, BIG), 0, "no preview: the object is drawn as it always was");
}

#[test]
fn the_preview_does_not_flicker_around_the_threshold() {
    let doc = document(&[Some(1), None], BIG);
    // 900 x 500 at zoom 0.8 is 720 x 400 = 288 000 of 1 105 000 (26 %)
    let mut t = open(doc, View { x: 100.0, y: 100.0, zoom: 0.8 });
    assert_eq!(t.app().links.shown_previews().len(), 1, "26 % shows it");
    // 0.7: 630 x 350 = 220 500 (20 %): still shown. 0.6: 540 x 300 (14.7 %): gone. 0.7 again: not back before 25 %.
    for (zoom, shown) in [(0.7, true), (0.6, false), (0.7, false), (0.8, true)] {
        t.app().set_view(View { x: 100.0, y: 100.0, zoom });
        settle(&mut t);
        assert_eq!(!t.app().links.shown_previews().is_empty(), shown, "zoom {zoom}");
    }
}

#[test]
fn the_option_off_changes_nothing_on_the_screen() {
    if !can_render() {
        return;
    }
    let doc = document(&[Some(1), None], BIG);
    let mut t = open(doc, View { x: 100.0, y: 100.0, zoom: 1.0 });
    t.app().links.zoom_into = false;
    settle(&mut t);
    assert!(t.app().links.shown_previews().is_empty());
    let before = t.h.render().expect("render");
    // what the linked page holds does not show: changing it changes no pixel
    let page = t.app().ed.doc.pages[1].id.clone();
    t.app().ed.doc.pages[1].objects.push(marker(100.0, 100.0, 300.0, 300.0, RED));
    t.app().ed.current = t.app().ed.doc.pages[0].id.clone();
    let _ = page;
    settle(&mut t);
    let after = t.h.render().expect("render");
    assert!(before.as_raw() == after.as_raw(), "the screen changed with the option off");
}

#[test]
fn a_cycle_and_a_link_to_the_same_page_end_and_draw_each_object_once_at_most() {
    // A -> B -> A
    let mut t = open(document(&[Some(1), Some(0)], BIG), View { x: 100.0, y: 100.0, zoom: 1.0 });
    let shown = t.app().links.shown_previews();
    assert!(!shown.is_empty() && shown.len() <= 2, "{shown:?}");
    // a link to the page the object is on
    let mut doc = document(&[Some(0)], BIG);
    doc.pages[0].objects.last_mut().unwrap().link = Some(doc.pages[0].id.clone());
    let mut t2 = open(doc, View { x: 100.0, y: 100.0, zoom: 1.0 });
    assert!(t2.app().links.shown_previews().is_empty(), "the page it is on is no preview");
    let _ = &mut t;
}

#[test]
fn only_two_levels_are_drawn() {
    // A -> B -> C -> D: the objects of A and of B show their page, the one of C does not
    let mut t = open(document(&[Some(1), Some(2), Some(3), None], BIG), View { x: 100.0, y: 100.0, zoom: 1.0 });
    let mut shown = t.app().links.shown_previews();
    shown.sort_by(|a, b| a.0.cmp(&b.0));
    let mut expected = vec![linked(&mut t, 0), linked(&mut t, 1)];
    expected.sort_by(|a, b| a.0.cmp(&b.0));
    assert_eq!(shown, expected, "B and C are drawn, D is not");
}

#[test]
fn a_locked_object_a_hidden_layer_a_broken_link_and_a_turned_object_show_nothing() {
    let id = |t: &mut T| linked(t, 0);
    let mut t = open(document(&[Some(1), None], BIG), View { x: 100.0, y: 100.0, zoom: 1.0 });
    let o = id(&mut t);
    t.app().ed.doc.pages[0].objects.iter_mut().find(|x| x.id == o).unwrap().locked = true;
    settle(&mut t);
    assert!(t.app().links.shown_previews().is_empty(), "locked");
    let mut t = open(document(&[Some(1), None], BIG), View { x: 100.0, y: 100.0, zoom: 1.0 });
    let o = id(&mut t);
    t.app().ed.doc.pages[0].layers.push(Layer { id: Id::from("hidden"), name: "h".into(), visible: false, locked: false });
    t.app().ed.doc.pages[0].objects.iter_mut().find(|x| x.id == o).unwrap().layer = Id::from("hidden");
    settle(&mut t);
    assert!(t.app().links.shown_previews().is_empty(), "hidden layer");
    let mut t = open(document(&[Some(1), None], BIG), View { x: 100.0, y: 100.0, zoom: 1.0 });
    let o = id(&mut t);
    t.app().ed.doc.pages[0].objects.iter_mut().find(|x| x.id == o).unwrap().link = Some(Id::from("no such page"));
    settle(&mut t);
    assert!(t.app().links.shown_previews().is_empty(), "broken link");
    let mut turned = BIG;
    turned.angle = 0.4;
    let mut t = open(document(&[Some(1), None], turned), View { x: 100.0, y: 100.0, zoom: 1.0 });
    assert!(t.app().links.shown_previews().is_empty(), "turned object");
}

#[test]
fn an_empty_linked_page_gives_an_empty_frame_and_a_page_deleted_meanwhile_ends_the_preview() {
    let mut doc = document(&[Some(1), None], BIG);
    doc.pages[1].objects.clear();
    let mut t = open(doc, View { x: 100.0, y: 100.0, zoom: 1.0 });
    assert_eq!(t.app().links.shown_previews().len(), 1, "an empty page still has its frame");
    let target = t.app().ed.doc.pages[1].id.clone();
    t.app().ed.remove_page(&target);
    settle(&mut t);
    assert!(t.app().links.shown_previews().is_empty(), "the page is gone");
}

fn export_svg(t: &mut T) -> String {
    let app = t.app();
    inkboard_core::svg::export(&app.ed.doc, app.ed.page(), None, &app.measurer, &inkboard_core::svg::SvgOptions { padding: 10.0, transparent: false }).unwrap()
}

#[test]
fn the_preview_is_not_in_the_exports() {
    let doc = document(&[Some(1), None], BIG);
    let mut t = open(doc, View { x: 100.0, y: 100.0, zoom: 1.0 });
    assert_eq!(t.app().links.shown_previews().len(), 1);
    let on = export_svg(&mut t);
    t.app().links.zoom_into = false;
    settle(&mut t);
    let off = export_svg(&mut t);
    assert_eq!(on, off, "the SVG is the same with the preview on or off");
    assert_eq!(inkboard_formats::raster::svg_to_png(&on, 1.0).unwrap(), inkboard_formats::raster::svg_to_png(&off, 1.0).unwrap());
    let _: Option<&egui::Context> = None;
}

/// A page of `n` small shapes in a grid.
fn crowd(page: &mut Page, n: usize) {
    for i in 0..n {
        let (x, y) = (f64::from(u32::try_from(i % 50).unwrap()) * 60.0, f64::from(u32::try_from(i / 50).unwrap()) * 40.0);
        page.objects.push(marker(x, y, 50.0, 30.0, Color::Rgb(0x99, 0xcc, 0xff)));
    }
}

fn mean_frame_ms(t: &mut T, frames: usize) -> f64 {
    for _ in 0..3 {
        t.h.step();
    }
    let started = std::time::Instant::now();
    for _ in 0..frames {
        t.app().ed.doc.pages[0].view.x += 0.001;
        t.h.step();
    }
    started.elapsed().as_secs_f64() * 1000.0 / frames as f64
}

/// Measured, not asserted in the normal run (it takes a while, and the numbers depend on the build): `cargo test -p inkboard-app --release
/// -- --ignored --nocapture deep_zoom_cost`.
#[test]
#[ignore = "a measurement"]
fn deep_zoom_cost() {
    // a page of 2 000 objects with 5 linked objects in view, each leading to a page of 2 000 objects
    let mut doc = Document::new("cost");
    crowd(&mut doc.pages[0], 2000);
    let mut targets = Vec::new();
    for n in 0..5 {
        let mut p = Page::new(&format!("T{n}"));
        crowd(&mut p, 2000);
        targets.push(p.id.clone());
        doc.pages.push(p);
    }
    for (i, id) in targets.iter().enumerate() {
        let mut o = Object::new_box(
            BoxGeom::Rect,
            Frame::new(100.0 + 20.0 * f64::from(u32::try_from(i).unwrap()), 100.0, 900.0, 500.0),
            Style::default(),
            Label::default(),
        );
        o.link = Some(id.clone());
        doc.pages[0].objects.push(o);
    }
    let mut t = open(doc, View { x: 100.0, y: 100.0, zoom: 1.0 });
    let with = mean_frame_ms(&mut t, 20);
    let shown = t.app().links.shown_previews().len();
    t.app().links.zoom_into = false;
    let without = mean_frame_ms(&mut t, 20);
    println!("2000 objects, 5 previews of 2000: {with:.1} ms with ({shown} previews), {without:.1} ms without ({:.2}x)", with / without);
    // a page of 100 000 objects: the option on, with no preview shown, against the option off
    let mut big = Document::new("big");
    crowd(&mut big.pages[0], 100_000);
    let mut t = open(big, View { x: 0.0, y: 0.0, zoom: 0.05 });
    let on = mean_frame_ms(&mut t, 10);
    t.app().links.zoom_into = false;
    let off = mean_frame_ms(&mut t, 10);
    println!("100 000 objects, no preview: {on:.1} ms option on, {off:.1} ms option off ({:.2}x)", on / off);
}

/// The pixels of the screen rectangle of the big object, as a flat list.
fn pixels_inside(t: &mut T, frame: Frame) -> Vec<u8> {
    let image = t.h.render().expect("render");
    let (c, v) = (t.app().canvas_rect.min, t.app().ed.page().view);
    let x0 = (c.x + (v.x + frame.x * v.zoom) as f32) as u32 + 2;
    let y0 = (c.y + (v.y + frame.y * v.zoom) as f32) as u32 + 2;
    let (x1, y1) = (((f64::from(x0) + frame.w * v.zoom) as u32 - 4).min(image.width()), ((f64::from(y0) + frame.h * v.zoom) as u32 - 4).min(image.height()));
    let mut out = Vec::new();
    for y in y0..y1 {
        for x in x0..x1 {
            out.extend_from_slice(&image.get_pixel(x, y).0);
        }
    }
    out
}

fn labelled(text: &str) -> Document {
    let mut doc = document(&[Some(1), None], BIG);
    let o = doc.pages[0].objects.last_mut().unwrap();
    o.style.fill = Some(Color::Rgb(255, 255, 200));
    if let Kind::Box(b) = &mut o.kind {
        b.label = Label::new(text, 64.0, Align::Center);
    }
    doc
}

#[test]
fn the_label_of_the_object_does_not_show_through_a_shown_preview() {
    if !can_render() {
        return;
    }
    let view = View { x: 100.0, y: 100.0, zoom: 1.0 };
    let mut with = open(labelled("Level one: zoom here"), view);
    assert_eq!(with.app().links.shown_previews().len(), 1);
    let a = pixels_inside(&mut with, BIG);
    let mut without = open(labelled(""), view);
    let b = pixels_inside(&mut without, BIG);
    assert!(a == b, "the label of the object is still seen inside the preview");
}

#[test]
fn an_object_without_a_preview_is_drawn_as_before_and_the_label_fades_with_the_appearance() {
    if !can_render() {
        return;
    }
    // option off: the label is there
    let view = View { x: 100.0, y: 100.0, zoom: 1.0 };
    let mut off = open(labelled("Level one: zoom here"), view);
    off.app().links.zoom_into = false;
    settle(&mut off);
    let off_pixels = pixels_inside(&mut off, BIG);
    let mut blank = open(labelled(""), view);
    blank.app().links.zoom_into = false;
    settle(&mut blank);
    assert!(off_pixels != pixels_inside(&mut blank, BIG), "without a preview the label is drawn");
    // the first frame of the fade: the preview is not opaque yet, so the label is still all there, as without a preview
    let mut t = harness();
    t.app().ed.reset(labelled("Level one: zoom here"));
    t.app().fit_pending = false;
    t.app().set_view(view);
    t.h.step();
    t.app().links.zoom_into = true;
    t.h.step();
    if t.app().links.shown_previews().len() == 1 {
        // (the second frame shows the object for the first time with the option on: alpha is near nothing)
        let first = pixels_inside(&mut t, BIG);
        let differs = first.iter().zip(&off_pixels).filter(|(a, b)| a != b).count();
        assert!(differs < off_pixels.len() / 40, "the label is gone at once instead of fading: {differs} pixels differ");
    }
}

#[test]
fn a_wide_object_that_hangs_out_of_the_window_shows_its_page_with_a_smaller_visible_share() {
    let window = Rect::from_min_size(pos2(0.0, 0.0), vec2(1000.0, 800.0));
    // 70 % of the width, 12 % of the window visible: the box of a corner
    let wide = Rect::from_min_size(pos2(100.0, 662.8), vec2(700.0, 1000.0));
    assert!(crate::deep_zoom::wants_preview(wide, window, false), "wide and 12 % visible shows it");
    // 50 % of the width and the same visible share: not yet
    let narrow = Rect::from_min_size(pos2(100.0, 608.0), vec2(500.0, 1000.0));
    assert!(!crate::deep_zoom::wants_preview(narrow, window, false), "half the width is not enough");
    // 70 % wide but only 8 % visible: not yet
    let little = Rect::from_min_size(pos2(100.0, 714.0), vec2(700.0, 1000.0));
    assert!(!crate::deep_zoom::wants_preview(little, window, false), "8 % visible is not enough");
    // once shown it stays down to 45 % of the width and 6 % visible, and goes under them
    let still = Rect::from_min_size(pos2(100.0, 700.0), vec2(500.0, 1000.0));
    assert!(crate::deep_zoom::wants_preview(still, window, true), "500 wide, 100 high visible (6.25 %) is kept");
    assert!(!crate::deep_zoom::wants_preview(still, window, false), "and not shown from nothing");
    let width = Rect::from_min_size(pos2(100.0, 662.8), vec2(440.0, 1000.0));
    assert!(!crate::deep_zoom::wants_preview(width, window, true), "under 45 % of the width it stops");
    let share = Rect::from_min_size(pos2(100.0, 745.0), vec2(700.0, 1000.0));
    assert!(!crate::deep_zoom::wants_preview(share, window, true), "under 6 % visible it stops");
    // the old rule is untouched: a small object fully visible
    assert!(crate::deep_zoom::wants_preview(Rect::from_min_size(pos2(10.0, 10.0), vec2(500.0, 400.0)), window, false));
}
