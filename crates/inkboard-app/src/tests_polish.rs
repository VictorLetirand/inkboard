//! Small defects seen on screen: what is hidden under the cards, a cut name, the language of a new board, text on a dark board.

use crate::i18n::{Lang, set_for_thread};
use crate::tests::T;
use eframe::egui::{self, vec2};
use egui_kittest::Harness;
use inkboard_core::*;

/// The application in a window of `w` x `h`.
pub(crate) fn window(w: f32, h: f32) -> T {
    let mut harness = Harness::builder().with_size(vec2(w, h)).build_eframe(|cc| {
        let mut app = crate::app::App::build(cc, None, None, false);
        app.system_image = || None;
        app
    });
    harness.step();
    harness.step();
    let mut t = T { h: harness };
    t.app().last_autosave = crate::platform::Instant::now() + std::time::Duration::from_hours(24);
    for _ in 0..4 {
        t.h.step();
    }
    t
}

fn card(t: &mut T, id: &str) -> egui::Rect {
    t.h.ctx.memory(|m| m.area_rect(egui::Id::new(id))).unwrap_or_else(|| panic!("no card {id}"))
}

#[test]
fn fitting_the_view_leaves_nothing_under_the_cards() {
    for (w, h) in [(1024.0, 700.0), (1360.0, 860.0), (720.0, 480.0)] {
        let mut t = window(w, h);
        let tall = t.add_rect(0.0, 0.0, 300.0, 2000.0);
        t.app().fit_view(false);
        t.h.step();
        let f = t.frame(&tall);
        let (top, bottom) = (t.at(f.x, f.y), t.at(f.x + f.w, f.y + f.h));
        let above = card(&mut t, "tools").bottom().max(card(&mut t, "title").bottom());
        let below = card(&mut t, "zoom").top().min(card(&mut t, "pages").top()).min(card(&mut t, "help").top());
        assert!(top.y >= above, "{w}x{h}: the top ({}) is under the cards, which end at {above}", top.y);
        assert!(bottom.y <= below, "{w}x{h}: the bottom ({}) is under the cards, which begin at {below}", bottom.y);
    }
}

#[test]
fn a_long_board_name_is_not_cut_and_the_tools_do_not_move() {
    set_for_thread(Some(Lang::Fr));
    let mut t = window(1360.0, 860.0);
    let tools = card(&mut t, "tools");
    let name = "Architecture \u{e0} trois niveaux";
    t.app().ed.reset(Document::new(name));
    t.app().saved_rev = t.app().ed.revision();
    for _ in 0..4 {
        t.h.step();
    }
    let needed = t.h.ctx.fonts_mut(|f| f.layout_no_wrap(name.to_owned(), egui::FontId::proportional(14.0), egui::Color32::WHITE).size().x);
    let field = t.h.ctx.read_response(egui::Id::new("board-name")).expect("the name field").rect;
    assert!(field.width() >= needed, "the field is {} wide for a name of {needed}", field.width());
    assert_eq!(card(&mut t, "tools"), tools, "the tool bar stays where it was");
    assert!(!card(&mut t, "title").intersects(card(&mut t, "tools")));
    set_for_thread(None);
}

#[test]
fn a_new_board_is_named_in_the_language_of_the_interface() {
    for (lang, name) in [(Lang::Fr, "Sans titre"), (Lang::En, "Untitled")] {
        set_for_thread(Some(lang));
        let mut t = T::new();
        assert_eq!(t.app().ed.doc.name, name, "at start");
        t.app().ed.set_name("Plan");
        t.app().new_document();
        assert_eq!(t.app().ed.doc.name, name, "after New board");
    }
    set_for_thread(None);
}

#[test]
fn in_a_narrow_window_the_pages_sit_clear_of_the_other_cards() {
    for (w, h) in [(640.0, 480.0), (420.0, 700.0)] {
        let mut t = window(w, h);
        for i in 0..3 {
            t.app().ed.add_page(&format!("A rather long page name {i}"));
        }
        for _ in 0..4 {
            t.h.step();
        }
        let (pages, screen) = (card(&mut t, "pages"), t.h.ctx.content_rect());
        assert!(screen.contains_rect(pages), "{w}x{h}: the pages leave the window: {pages:?}");
        for other in ["zoom", "help", "tools", "title"] {
            let r = card(&mut t, other);
            assert!(!pages.shrink(1.0).intersects(r), "{w}x{h}: the pages are on top of {other}: {pages:?} / {r:?}");
        }
    }
}

/// A character the fonts do not have is drawn as a square.
#[test]
fn the_signs_of_the_page_bar_exist_in_the_fonts() {
    let t = T::new();
    let font = egui::FontId::proportional(13.0);
    for sign in crate::chrome::PAGE_SIGNS {
        assert!(t.h.ctx.fonts_mut(|f| f.has_glyphs(&font, sign)), "no glyph for {sign:?}");
    }
}

/// The fonts shipped with the application (always used on the web) lack some signs the interface writes: they showed as squares.
#[test]
fn the_signs_of_the_interface_exist_with_the_built_in_fonts() {
    let mut t = T::new();
    t.app().fonts_pref = true;
    for _ in 0..4 {
        t.h.step();
    }
    let font = egui::FontId::proportional(13.0);
    let signs = ["\u{2190}", "\u{2191}", "\u{2192}", "\u{2193}", "\u{25b2}", "\u{25bc}", "\u{25cf}", "\u{b7}"];
    let missing: Vec<&str> = signs.into_iter().filter(|s| !t.h.ctx.fonts_mut(|f| f.has_glyphs(&font, s))).collect();
    assert!(missing.is_empty(), "shown as squares: {missing:?}");
}

/// The main menu remembers how far it was scrolled. A sub-menu button scrolled out of sight can then lie under the menu button: egui
/// takes it as hovered, opens its sub-menu, which takes the click as one outside and closes everything, so the menu never opens again.
#[test]
fn the_main_menu_opens_again_however_far_it_was_scrolled() {
    use eframe::egui::{Event, Key, Modifiers, MouseWheelUnit, pos2};
    let mut t = window(1360.0, 700.0);
    let button = pos2(33.0, 33.0);
    let click = |t: &mut T| {
        t.mv(button);
        t.button(button, true, Modifiers::NONE);
        t.button(button, false, Modifiers::NONE);
        for _ in 0..4 {
            t.h.step();
        }
    };
    let entries =
        |t: &mut T| crate::help::marked(&t.h.ctx).iter().filter(|(_, key)| key == "Join a session\u{2026}" || key == "Insert" || key == "Select all").count();
    for scroll in (20..=420).step_by(20) {
        click(&mut t);
        assert!(entries(&mut t) > 0, "scrolled by {scroll}: the menu does not open");
        t.mv(pos2(150.0, 400.0));
        t.h.event(Event::MouseWheel { unit: MouseWheelUnit::Point, delta: vec2(0.0, -2_000.0), modifiers: Modifiers::NONE });
        for _ in 0..30 {
            t.h.step();
        }
        t.h.event(Event::MouseWheel { unit: MouseWheelUnit::Point, delta: vec2(0.0, 2_000.0), modifiers: Modifiers::NONE });
        for _ in 0..30 {
            t.h.step();
        }
        t.h.event(Event::MouseWheel { unit: MouseWheelUnit::Point, delta: vec2(0.0, -f32::from(u16::try_from(scroll).unwrap())), modifiers: Modifiers::NONE });
        for _ in 0..30 {
            t.h.step();
        }
        t.h.key_press(Key::Escape);
        for _ in 0..4 {
            t.h.step();
        }
        t.mv(pos2(700.0, 500.0));
        t.h.step();
        click(&mut t);
        assert!(entries(&mut t) > 0, "after scrolling by {scroll} and Escape, the menu does not open again");
        t.h.key_press(Key::Escape);
        for _ in 0..4 {
            t.h.step();
        }
    }
}
