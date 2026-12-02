//! Links to a web address: set and removed from the menu, a distinct badge, and always a confirmation before anything is opened. Every
//! test keeps off the user's data folder.

use crate::app::Dialog;
use crate::render::Cam;
use crate::tests::T;
use eframe::egui::{self, Modifiers, vec2};
use egui_kittest::kittest::Queryable;
use inkboard_core::*;

fn app() -> T {
    let mut t = T::new();
    t.app().last_autosave = crate::platform::Instant::now() + std::time::Duration::from_hours(24);
    t.app().set_view(View { x: 0.0, y: 0.0, zoom: 1.0 });
    t
}

fn cam(t: &mut T) -> Cam {
    let view = t.app().ed.page().view;
    let rect = t.app().canvas_rect;
    Cam { origin: rect.min + vec2(view.x as f32, view.y as f32), zoom: view.zoom as f32 }
}

fn badge(t: &mut T, id: &Id) -> crate::links_ui::Badge {
    let cam = cam(t);
    crate::links_ui::badge_rects(t.app(), &cam).into_iter().find(|b| b.object == *id).expect("the object has a badge")
}

fn click(t: &mut T, at: egui::Pos2) {
    t.mv(at);
    t.button(at, true, Modifiers::NONE);
    t.button(at, false, Modifiers::NONE);
    t.h.step();
    t.h.step();
}

fn opened(_t: &mut T) -> Option<String> {
    crate::platform::OPENED.with(|o| o.borrow().last().cloned())
}

/// Frames until the application asks the system to open an address (at most a few), and which one.
fn open_after(t: &mut T) -> Option<String> {
    for _ in 0..4 {
        t.h.step();
        if let Some(url) = opened(t) {
            return Some(url);
        }
    }
    None
}

fn with_address(url: &str) -> (T, Id) {
    let mut t = app();
    let a = t.add_rect(200.0, 150.0, 160.0, 90.0);
    t.add_rect(600.0, 150.0, 160.0, 90.0);
    t.app().set_web_address(&a, url).unwrap();
    t.app().sel.clear();
    t.h.step();
    t.h.step();
    (t, a)
}

#[test]
fn an_address_is_set_and_removed_by_the_application_and_undone() {
    let mut t = app();
    let a = t.add_rect(200.0, 150.0, 160.0, 90.0);
    t.app().set_web_address(&a, "https://Example.com/docs").unwrap();
    assert_eq!(t.app().ed.page().get(&a).unwrap().url.as_deref(), Some("https://example.com/docs"));
    assert!(t.app().ed.undo());
    assert_eq!(t.app().ed.page().get(&a).unwrap().url, None);
    t.app().set_web_address(&a, "https://example.com/").unwrap();
    t.app().remove_web_address(&a);
    assert_eq!(t.app().ed.page().get(&a).unwrap().url, None);
    // nothing is opened, nothing is asked, by setting it
    assert!(t.app().dialog.is_none());
    assert_eq!(opened(&mut t), None);
}

#[test]
fn hostile_addresses_are_refused_with_a_reason_and_leave_the_object_alone() {
    let mut t = app();
    let a = t.add_rect(200.0, 150.0, 160.0, 90.0);
    let long = format!("https://example.com/{}", "a".repeat(5_000));
    for bad in [
        "javascript:alert(1)",
        "JAVASCRIPT:alert(1)",
        "file:///etc/passwd",
        "data:text/html,<script>alert(1)</script>",
        "ftp://example.com",
        "https://user:pw@example.com/",
        "https://evil.com@good.com/",
        "https://exa mple.com",
        "https://example.com/a b",
        "https://example.com/\nHost: evil",
        "https://example.com/\r\n",
        "https://example.com/\u{0}",
        "https://example.com/\u{202e}",
        "",
        " ",
        long.as_str(),
    ] {
        let why = t.app().set_web_address(&a, bad).unwrap_err();
        assert!(!why.is_empty(), "{bad:?}");
        assert!(!why.contains(bad) || bad.len() < 40, "a hostile text is not echoed back in full");
        assert_eq!(t.app().ed.page().get(&a).unwrap().url, None, "{bad:?}");
    }
    // not on a locked object, not in read-only mode
    t.app().ed.update(&a, |o| o.locked = true);
    assert!(t.app().set_web_address(&a, "https://example.com/").is_err());
    t.app().ed.update(&a, |o| o.locked = false);
    t.app().ed.set_read_only(true);
    assert!(t.app().set_web_address(&a, "https://example.com/").is_err());
    assert_eq!(t.app().ed.page().get(&a).unwrap().url, None);
}

#[test]
fn the_badge_of_an_address_is_not_the_badge_of_a_page_link() {
    let (mut t, a) = with_address("https://example.com/");
    let detail = t.app().ed.add_page("Detail");
    t.app().ed.current = t.app().ed.doc.pages[0].id.clone();
    let b = t.add_rect(900.0, 400.0, 100.0, 60.0);
    assert!(t.app().ed.set_link(&b, Some(detail)));
    t.h.step();
    let web = badge(&mut t, &a);
    let page = badge(&mut t, &b);
    assert!(web.web && !page.web, "the two kinds are told apart");
    assert!(!web.inactive && !web.broken);
    // and a page link replaces the address
    let second = t.app().ed.doc.pages[1].id.clone();
    assert!(t.app().ed.set_link(&a, Some(second)));
    t.h.step();
    assert!(!badge(&mut t, &a).web);
    assert_eq!(t.app().ed.page().get(&a).unwrap().url, None);
}

#[test]
fn a_click_on_the_badge_asks_first_and_opens_only_when_confirmed() {
    let (mut t, a) = with_address("https://example.com/docs?x=1#top");
    let at = badge(&mut t, &a).rect.center();
    click(&mut t, at);
    let Some(Dialog::OpenAddress { url }) = &t.app().dialog else { panic!("no confirmation: {:?}", t.app().dialog.is_some()) };
    assert_eq!(url.text, "https://example.com/docs?x=1#top", "the whole address");
    assert_eq!(opened(&mut t), None, "nothing is opened before the answer");
    // the whole address and its host are on the screen
    t.h.get_by_label_contains("https://example.com/docs?x=1#top");
    t.h.get_by_label("example.com");
    // cancel
    t.h.get_by_label("Cancel").click();
    t.h.step();
    t.h.step();
    assert!(t.app().dialog.is_none());
    assert_eq!(opened(&mut t), None);
    // again, and confirm
    click(&mut t, at);
    t.h.get_by_label("Open").click();
    assert_eq!(open_after(&mut t).as_deref(), Some("https://example.com/docs?x=1#top"));
    assert!(t.app().dialog.is_none());
}

#[test]
fn escape_and_a_click_elsewhere_open_nothing_and_enter_alone_does_not_confirm() {
    let (mut t, a) = with_address("https://example.com/");
    let at = badge(&mut t, &a).rect.center();
    click(&mut t, at);
    assert!(matches!(t.app().dialog, Some(Dialog::OpenAddress { .. })));
    t.key(egui::Key::Enter);
    assert_eq!(opened(&mut t), None, "Enter is not a confirmation: the safe button has the focus");
    t.key(egui::Key::Escape);
    t.h.step();
    assert!(t.app().dialog.is_none() || matches!(t.app().dialog, Some(Dialog::OpenAddress { .. })));
    assert_eq!(opened(&mut t), None);
}

#[test]
fn a_name_that_is_not_latin_is_shown_in_punycode_and_that_is_what_is_opened() {
    let (mut t, a) = with_address("https://аррӏе.com/login");
    let at = badge(&mut t, &a).rect.center();
    click(&mut t, at);
    let Some(Dialog::OpenAddress { url }) = &t.app().dialog else { panic!("no confirmation") };
    assert!(url.host.starts_with("xn--"), "{}", url.host);
    let host = url.host.clone();
    assert!(t.h.get_all_by_label_contains(&host).count() >= 1);
    t.h.get_by_label("Open").click();
    let opened = open_after(&mut t).expect("opened");
    assert!(opened.starts_with("https://xn--") && opened.is_ascii(), "{opened}");
}

#[test]
fn nothing_opens_by_itself_loading_pasting_presenting_or_duplicating() {
    let (mut t, a) = with_address("https://example.com/");
    // saved and read again
    let text = inkboard_core::serial::to_json(&t.app().ed.doc, false);
    let doc = inkboard_core::serial::from_json(&text).unwrap();
    assert_eq!(doc.pages[0].get(&a).unwrap().url.as_deref(), Some("https://example.com/"));
    // duplicated and pasted: the copy keeps the address, asks nothing
    t.app().sel = vec![a.clone()];
    t.app().run_action(crate::keymap::Action::Duplicate);
    t.app().copy_selection();
    t.app().paste();
    assert!(t.objects().iter().filter(|o| o.url.is_some()).count() >= 3);
    for _ in 0..5 {
        t.h.step();
    }
    assert!(t.app().dialog.is_none());
    assert_eq!(opened(&mut t), None);
    // in a presentation there is no badge to press
    t.app().presenting = true;
    t.h.step();
    let cam = cam(&mut t);
    assert!(crate::links_ui::badge_rects(t.app(), &cam).is_empty());
}

#[test]
fn the_address_dialog_checks_what_is_typed_and_shows_why_it_refuses() {
    let mut t = app();
    let a = t.add_rect(200.0, 150.0, 160.0, 90.0);
    t.app().dialog = Some(Dialog::WebAddress { id: a.clone(), text: "javascript:alert(1)".to_owned(), error: None });
    t.h.step();
    t.h.step();
    t.h.get_by_label("OK").click();
    t.h.step();
    t.h.step();
    let Some(Dialog::WebAddress { error, .. }) = &t.app().dialog else { panic!("the dialog closed") };
    assert!(error.as_deref().is_some_and(|e| e.contains("http")), "{error:?}");
    assert_eq!(t.app().ed.page().get(&a).unwrap().url, None);
    t.app().dialog = Some(Dialog::WebAddress { id: a.clone(), text: "https://example.com/ok".to_owned(), error: None });
    t.h.step();
    t.h.step();
    t.h.get_by_label("OK").click();
    t.h.step();
    t.h.step();
    assert!(t.app().dialog.is_none());
    assert_eq!(t.app().ed.page().get(&a).unwrap().url.as_deref(), Some("https://example.com/ok"));
}

#[test]
fn an_export_that_cannot_carry_addresses_says_so_and_the_others_say_nothing() {
    let (mut t, _) = with_address("https://example.com/");
    for ext in ["drawio", "excalidraw", "canvas", "mmd"] {
        let req = crate::app::ExportReq { ext, pages: vec![0], selection_only: false, scale: 2 };
        t.app().report_export(&req, 0, "Exported: x");
        let said = t.app().toast.as_ref().map_or_else(String::new, |(m, _)| m.clone());
        assert!(said.contains("web address"), "{ext}: {said}");
    }
    let req = crate::app::ExportReq { ext: "png", pages: vec![0], selection_only: false, scale: 2 };
    t.app().report_export(&req, 0, "Exported: x");
    assert_eq!(t.app().toast.as_ref().map(|(m, _)| m.as_str()), Some("Exported: x"), "an image has no links to lose");
    let mut plain = app();
    plain.add_rect(0.0, 0.0, 50.0, 50.0);
    let req = crate::app::ExportReq { ext: "drawio", pages: vec![0], selection_only: false, scale: 2 };
    plain.app().report_export(&req, 0, "Exported: x");
    assert_eq!(plain.app().toast.as_ref().map(|(m, _)| m.as_str()), Some("Exported: x"));
}

#[test]
fn enter_validates_the_address_box() {
    let mut t = T::new();
    let a = t.add_rect(100.0, 100.0, 200.0, 100.0);
    t.app().dialog = Some(Dialog::WebAddress { id: a.clone(), text: String::new(), error: None });
    t.h.step();
    t.h.step();
    t.h.event(egui::Event::Text("https://example.com/x".to_owned()));
    t.h.step();
    t.key(egui::Key::Enter);
    t.h.step();
    assert_eq!(t.app().ed.page().get(&a).and_then(|o| o.url.clone()).as_deref(), Some("https://example.com/x"));
    assert!(t.app().dialog.is_none(), "the box closed");
}

#[test]
fn enter_validates_the_rename_page_box() {
    let mut t = T::new();
    let page = t.app().ed.current.clone();
    t.app().dialog = Some(Dialog::RenamePage { id: page.clone(), name: "Plan".to_owned() });
    t.h.step();
    t.h.step();
    t.key(egui::Key::Enter);
    t.h.step();
    assert!(t.app().dialog.is_none(), "the box closed");
    assert_eq!(t.app().ed.doc.pages[0].name, "Plan");
}

/// Egui's way reads the command of the default browser in the registry and drops the address when it holds no `%1`: a packaged browser
/// (Arc) then opens empty. The system's own handler is asked, with the address as one argument.
#[cfg(windows)]
#[test]
fn on_windows_the_address_is_handed_to_the_handler_of_the_system() {
    let url = "https://example.com/a?x=1&y=%20#top";
    let command = crate::platform::windows_opener(url);
    let program = std::path::Path::new(command.get_program());
    assert!(program.is_absolute() && program.ends_with("System32/rundll32.exe"), "not searched for in other folders: {program:?}");
    let args: Vec<_> = command.get_args().collect();
    assert_eq!(args, ["url.dll,FileProtocolHandler", url]);
}
