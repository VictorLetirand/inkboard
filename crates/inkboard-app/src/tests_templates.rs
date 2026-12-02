//! "New from template": each template is built in code, in the language of the interface, and obeys the same confirmation as "New board".

use crate::app::Dialog;
use crate::templates::Template;
use crate::tests::T;
use crate::tests_ui::isolated_in;
use egui_kittest::kittest::Queryable;
use inkboard_core::layout_check::{Options, Severity, check};
use inkboard_core::*;

fn texts(doc: &Document) -> Vec<String> {
    let mut all = Vec::new();
    for o in doc.pages.iter().flat_map(|p| p.objects.iter()) {
        match &o.kind {
            Kind::Box(b) => all.push(b.label.text.to_plain()),
            Kind::Connector(c) => all.extend(c.label.iter().map(|l| l.text.to_plain())),
            _ => {}
        }
    }
    all.retain(|t| !t.is_empty());
    all
}

#[test]
fn there_are_six_templates_and_the_first_is_empty() {
    assert_eq!(Template::ALL.len(), 6);
    assert_eq!(Template::ALL[0], Template::Blank);
    let blank = Template::Blank.document();
    assert!(blank.pages.iter().all(|p| p.objects.is_empty()));
    for template in &Template::ALL[1..] {
        let doc = template.document();
        assert_eq!(doc.pages.len(), 1, "{template:?}");
        assert!(doc.pages[0].objects.len() >= 8, "{template:?} has {} objects", doc.pages[0].objects.len());
        assert!(!texts(&doc).is_empty(), "{template:?} has no text");
    }
}

#[test]
fn every_template_is_a_sound_board_without_external_resources() {
    for template in Template::ALL {
        let doc = template.document();
        let page = &doc.pages[0];
        assert!(doc.assets.is_empty(), "{template:?}: no image from outside");
        assert!(page.objects.iter().all(|o| !matches!(o.kind, Kind::Image(_))), "{template:?}");
        let ids: std::collections::HashSet<&Id> = page.objects.iter().map(|o| &o.id).collect();
        assert_eq!(ids.len(), page.objects.len(), "{template:?}: ids are unique");
        for o in &page.objects {
            if let Kind::Connector(c) = &o.kind {
                for end in [&c.start, &c.end] {
                    assert!(end.target().is_some_and(|t| ids.contains(t)), "{template:?}: an arrow end is not bound to an object");
                }
            }
        }
        let report = check(page, &Options::default());
        let errors: Vec<_> = report.issues.iter().filter(|i| i.severity == Severity::Error).map(|i| (i.kind, i.message.clone())).collect();
        assert!(errors.is_empty(), "{template:?}: {errors:?}");
        // it round trips through the file as any board
        assert_eq!(inkboard_core::serial::from_json(&inkboard_core::serial::to_json(&doc, false)).unwrap(), doc, "{template:?}");
    }
}

#[test]
fn the_texts_are_translated_and_the_two_languages_build_the_same_board() {
    use crate::i18n::{Lang, set_for_thread};
    set_for_thread(Some(Lang::En));
    let english: Vec<Document> = Template::ALL.iter().map(|t| t.document()).collect();
    set_for_thread(Some(Lang::Fr));
    let french: Vec<Document> = Template::ALL.iter().map(|t| t.document()).collect();
    set_for_thread(None);
    for ((template, en), fr) in Template::ALL.iter().zip(&english).zip(&french) {
        assert_eq!(en.pages[0].objects.len(), fr.pages[0].objects.len(), "{template:?}");
        let (a, b) = (texts(en), texts(fr));
        assert_eq!(a.len(), b.len(), "{template:?}");
        for (x, y) in a.iter().zip(&b) {
            assert_ne!(x, y, "{template:?}: {x:?} is not translated");
        }
    }
}

#[test]
fn a_template_replaces_a_saved_board_at_once_and_asks_first_for_an_unsaved_one() {
    isolated_in("tests_templates", "a_template_replaces_a_saved_board_at_once_and_asks_first_for_an_unsaved_one", |_| {
        let mut t = T::new();
        t.app().last_autosave = crate::platform::Instant::now() + std::time::Duration::from_hours(24);
        // an empty board: no question
        t.app().request_new_from_template(Template::Kanban);
        assert!(t.app().dialog.is_none());
        let kanban = t.objects().len();
        assert!(kanban >= 8);
        // a board with unsaved changes: the same confirmation as "New board", and nothing changes before the answer
        t.add_rect(0.0, 0.0, 50.0, 50.0);
        let before = t.objects();
        assert!(t.app().dirty());
        t.app().request_new_from_template(Template::Swot);
        assert!(matches!(t.app().dialog, Some(Dialog::ConfirmNew)));
        t.h.step();
        t.h.step();
        assert_eq!(t.objects(), before, "nothing changed yet");
        t.h.get_by_label("Cancel").click();
        t.h.step();
        t.h.step();
        assert!(t.app().dialog.is_none());
        assert_eq!(t.objects(), before, "cancelled: kept");
        // cancelling forgets the template: a plain New board then makes an empty board
        t.app().request_new_document();
        t.h.step();
        t.h.step();
        t.h.get_by_label("New board").click();
        t.h.step();
        t.h.step();
        assert!(t.objects().is_empty(), "the cancelled template is not applied by the next New board");
        // confirmed: the template, with no trace of the former board
        t.add_rect(0.0, 0.0, 50.0, 50.0);
        t.app().request_new_from_template(Template::Retrospective);
        t.h.step();
        t.h.step();
        t.h.get_by_label("New board").click();
        t.h.step();
        t.h.step();
        let texts_now = texts(&t.app().ed.doc);
        assert!(texts_now.iter().any(|s| s == "What went well"), "{texts_now:?}");
        assert!(t.app().path.is_none(), "a new unsaved board");
        // and a template is one board: undo has nothing from before it
        assert!(!t.app().ed.undo(), "the history starts with the template");
    });
}

/// Relative luminance (WCAG) of a colour as shown on a light board.
fn luminance(c: Color) -> f64 {
    let (r, g, b) = c.resolve(false);
    let part = |v: u8| {
        let v = f64::from(v) / 255.0;
        if v <= 0.040_45 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
    };
    0.2126 * part(r) + 0.7152 * part(g) + 0.0722 * part(b)
}

/// The text of a shape takes the colour of its outline: with a pale outline it cannot be read on the filling.
#[test]
fn the_texts_of_the_templates_can_be_read_on_their_filling() {
    for template in &Template::ALL[1..] {
        for o in &template.document().pages[0].objects {
            let Kind::Box(b) = &o.kind else { continue };
            // a sticky note writes its text in its own dark colour
            if matches!(b.geom, BoxGeom::Sticky) || b.label.text.to_plain().is_empty() {
                continue;
            }
            let (a, c) = (luminance(o.style.stroke), luminance(o.style.fill.expect("filled")));
            let contrast = (a.max(c) + 0.05) / (a.min(c) + 0.05);
            assert!(contrast >= 4.5, "{template:?} \"{}\": contrast {contrast:.1}", b.label.text.to_plain());
        }
    }
}
