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
    let name = "Architecture à trois niveaux";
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
