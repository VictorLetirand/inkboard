//! Text search across a document: pure, read-only.

use crate::model::{Document, Id, Kind, Object};

/// One matching object: its page and its id.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchHit {
    pub page: Id,
    pub object: Id,
}

/// Objects whose text contains `query`, ordered by page, then by drawing order.
///
/// Case-insensitive (Unicode lowercase) substring match; accents count. An empty query matches nothing.
/// Objects on hidden layers are skipped; locked objects are found. An object is reported once however many times it matches.
#[must_use]
pub fn find(doc: &Document, query: &str) -> Vec<SearchHit> {
    if query.is_empty() {
        return Vec::new();
    }
    let needle = query.to_lowercase();
    let mut hits = Vec::new();
    for page in &doc.pages {
        for o in page.objects.iter().filter(|o| page.is_visible(o)) {
            if matches(o, &needle) {
                hits.push(SearchHit { page: page.id.clone(), object: o.id.clone() });
            }
        }
    }
    hits
}

fn contains(text: &str, needle: &str) -> bool {
    text.to_lowercase().contains(needle)
}

fn matches(o: &Object, needle: &str) -> bool {
    match &o.kind {
        Kind::Box(b) => contains(&b.label.text.to_plain(), needle),
        Kind::Connector(c) => c.label.as_ref().is_some_and(|l| contains(&l.text.to_plain(), needle)),
        Kind::Table(t) => t.cells.iter().any(|c| contains(&c.to_plain(), needle)),
        Kind::Image(i) => i.latex.as_deref().is_some_and(|s| contains(s, needle)),
        Kind::Pen(_) => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::connector::{Connector, End};
    use crate::geom::{Frame, Pt};
    use crate::model::{BoxGeom, ImageObj, Label, Page, Table};
    use crate::style::Style;
    use crate::text::RichText;

    fn boxed(text: &str) -> Object {
        let label = Label { text: RichText::plain(text), ..Label::default() };
        Object::new_box(BoxGeom::Rect, Frame::new(0.0, 0.0, 10.0, 10.0), Style::default(), label)
    }

    fn doc_with(objects: Vec<Object>) -> Document {
        let mut doc = Document::new("t");
        doc.pages[0].objects = objects;
        doc
    }

    fn ids(hits: &[SearchHit]) -> Vec<&Id> {
        hits.iter().map(|h| &h.object).collect()
    }

    #[test]
    fn finds_shape_note_and_text_labels() {
        let a = boxed("Hello world");
        let b = boxed("nothing");
        let doc = doc_with(vec![a.clone(), b]);
        let hits = find(&doc, "world");
        assert_eq!(hits, vec![SearchHit { page: doc.pages[0].id.clone(), object: a.id }]);
    }

    #[test]
    fn finds_table_cells() {
        let mut t = Table::new(Pt::new(0.0, 0.0), 2, 2);
        t.cells[3] = RichText::plain("Needle");
        let o = Object::new(Kind::Table(t), Style::default());
        let doc = doc_with(vec![o.clone()]);
        assert_eq!(ids(&find(&doc, "needle")), vec![&o.id]);
    }

    #[test]
    fn finds_arrow_labels() {
        let mut c = Connector::new(End::free(Pt::new(0.0, 0.0)), End::free(Pt::new(50.0, 0.0)));
        c.label = Some(Label { text: RichText::plain("depends on"), ..Label::default() });
        let o = Object::new(Kind::Connector(c), Style::default());
        let doc = doc_with(vec![o.clone()]);
        assert_eq!(ids(&find(&doc, "DEPENDS")), vec![&o.id]);
    }

    #[test]
    fn finds_latex_source() {
        let img =
            ImageObj { frame: Frame::new(0.0, 0.0, 10.0, 10.0), asset: Id::from("a"), latex: Some(r"\frac{a}{b}".into()), mono: true, recolor: Vec::new() };
        let o = Object::new(Kind::Image(img), Style::default());
        let plain_image = Object::new(
            Kind::Image(ImageObj { frame: Frame::new(0.0, 0.0, 10.0, 10.0), asset: Id::from("b"), latex: None, mono: false, recolor: Vec::new() }),
            Style::default(),
        );
        let doc = doc_with(vec![o.clone(), plain_image]);
        assert_eq!(ids(&find(&doc, "frac")), vec![&o.id]);
    }

    #[test]
    fn ignores_strokes() {
        let pen = Object::new_pen(vec![Pt::new(0.0, 0.0), Pt::new(5.0, 5.0)], false, Style::default());
        assert!(find(&doc_with(vec![pen]), "a").is_empty());
    }

    #[test]
    fn is_case_insensitive_but_accents_count() {
        let a = boxed("Ärger");
        let doc = doc_with(vec![a.clone()]);
        assert_eq!(ids(&find(&doc, "ÄRGER")), vec![&a.id]);
        assert_eq!(ids(&find(&doc, "ärger")), vec![&a.id]);
        assert!(find(&doc, "arger").is_empty());
    }

    #[test]
    fn code_block_text_is_searched() {
        let mut o = boxed("fn main() {}");
        if let Kind::Box(b) = &mut o.kind {
            b.lang = Some(crate::highlight::Lang::Rust);
        }
        let doc = doc_with(vec![o.clone()]);
        assert_eq!(ids(&find(&doc, "MAIN()")), vec![&o.id]);
    }

    #[test]
    fn one_object_is_one_hit_even_with_several_occurrences() {
        let doc = doc_with(vec![boxed("ab ab ab")]);
        assert_eq!(find(&doc, "ab").len(), 1);
    }

    #[test]
    fn empty_query_matches_nothing() {
        let doc = doc_with(vec![boxed("text"), boxed("")]);
        assert!(find(&doc, "").is_empty());
    }

    #[test]
    fn hidden_layers_are_skipped_and_locked_objects_found() {
        let mut hidden = boxed("target");
        hidden.layer = Id::from("h");
        let mut locked = boxed("target");
        locked.locked = true;
        let mut doc = doc_with(vec![hidden, locked.clone()]);
        doc.pages[0].layers.push(crate::model::Layer { id: Id::from("h"), name: "Hidden".into(), visible: false, locked: false });
        assert_eq!(ids(&find(&doc, "target")), vec![&locked.id]);
    }

    #[test]
    fn hits_are_ordered_by_page_then_drawing_order() {
        let (a, b, c) = (boxed("x1"), boxed("x2"), boxed("x3"));
        let mut doc = Document::new("t");
        let mut p2 = Page::new("Page 2");
        doc.pages[0].objects = vec![a.clone(), b.clone()];
        p2.objects = vec![c.clone()];
        doc.pages.push(p2);
        let hits = find(&doc, "x");
        assert_eq!(ids(&hits), vec![&a.id, &b.id, &c.id]);
        assert_eq!(hits[0].page, doc.pages[0].id);
        assert_eq!(hits[2].page, doc.pages[1].id);
    }
}
