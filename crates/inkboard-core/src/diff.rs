//! Comparing two boards, and the JSON form of a layout check: what the `ink diff` and `ink check` commands print.
//!
//! Pages and objects are matched by identifier. Nothing here reads or writes a file.

use crate::layout_check::Report;
use crate::model::{Document, Id, Kind, Object, Page};
use serde_json::{Map, Value, json};
use std::collections::HashMap;

/// What changed in an object that exists on both sides.
#[derive(Clone, Debug, PartialEq)]
pub struct ObjectChange {
    pub id: Id,
    /// Short description of the object (`box "Hello"`), as it is after the change.
    pub what: String,
    /// The aspects that differ: `kind`, `text`, `position`, `style`, `binding`, `group`, `locked`, `layer`, `link`, `url`, `page`.
    pub aspects: Vec<&'static str>,
    /// The text before and after, when it changed.
    pub text: Option<(String, String)>,
    /// The names of the style properties that differ.
    pub style: Vec<String>,
}

/// An object that exists on one side only.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ObjectRef {
    pub id: Id,
    pub what: String,
    pub page: Id,
}

/// Differences between two boards.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Diff {
    pub name: Option<(String, String)>,
    pub background: bool,
    pub pages_added: Vec<(Id, String)>,
    pub pages_removed: Vec<(Id, String)>,
    pub pages_renamed: Vec<(Id, String, String)>,
    pub added: Vec<ObjectRef>,
    pub removed: Vec<ObjectRef>,
    pub modified: Vec<ObjectChange>,
    /// Pages whose layers (name, visibility, lock, number) differ.
    pub layers_changed: Vec<Id>,
    /// Pages where the objects that exist on both sides are stacked in a different order.
    pub order_changed: Vec<Id>,
}

impl Diff {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        *self == Diff::default()
    }
}

/// A short description of an object: its kind and, for what carries text, the start of it.
fn describe(o: &Object) -> String {
    let text = object_text(o);
    let shown: String = safe(&text.chars().take(30).collect::<String>());
    let ellipsis = if text.chars().count() > 30 { "..." } else { "" };
    let kind = match &o.kind {
        Kind::Box(_) => "box",
        Kind::Pen(_) => "stroke",
        Kind::Connector(_) => "connector",
        Kind::Image(_) => "image",
        Kind::Table(_) => "table",
    };
    if shown.is_empty() { kind.to_owned() } else { format!("{kind} \"{shown}{ellipsis}\"") }
}

/// Control characters (escape sequences, bells, carriage returns) would act on the terminal of whoever reads the output: they are shown as spaces.
fn safe(s: &str) -> String {
    s.chars().map(|c| if c.is_control() { ' ' } else { c }).collect()
}

/// The text an object carries: its label, the cells of a table, the label of an arrow, the source of a formula.
fn object_text(o: &Object) -> String {
    match &o.kind {
        Kind::Box(b) => b.label.text.to_plain(),
        Kind::Connector(c) => c.label.as_ref().map_or_default(|l| l.text.to_plain()),
        Kind::Table(t) => t.cells.iter().map(crate::text::RichText::to_plain).collect::<Vec<_>>().join(" | "),
        Kind::Image(i) => i.latex.clone().unwrap_or_default(),
        Kind::Pen(_) => String::new(),
    }
}

fn kind_name(o: &Object) -> &'static str {
    match &o.kind {
        Kind::Box(b) => match b.geom {
            crate::model::BoxGeom::Rect => "box:rect",
            crate::model::BoxGeom::Ellipse => "box:ellipse",
            crate::model::BoxGeom::Diamond => "box:diamond",
            crate::model::BoxGeom::Triangle => "box:triangle",
            crate::model::BoxGeom::Sticky => "box:sticky",
            crate::model::BoxGeom::Text => "box:text",
        },
        Kind::Pen(_) => "pen",
        Kind::Connector(_) => "connector",
        Kind::Image(_) => "image",
        Kind::Table(_) => "table",
    }
}

fn value<T: serde::Serialize>(v: &T) -> Value {
    serde_json::to_value(v).unwrap_or(Value::Null)
}

/// Where an object is, as data: frame, points, origin and column widths.
fn position(o: &Object) -> Value {
    match &o.kind {
        Kind::Box(b) => value(&b.frame),
        Kind::Image(i) => value(&i.frame),
        Kind::Pen(p) => value(&p.pts),
        Kind::Table(t) => json!([t.origin, t.col_w, t.row_h]),
        Kind::Connector(c) => value(&c.via),
    }
}

/// What a connector is attached to.
fn binding(o: &Object) -> Value {
    match &o.kind {
        Kind::Connector(c) => json!([c.start, c.end]),
        _ => Value::Null,
    }
}

fn changed_style(a: &Object, b: &Object) -> Vec<String> {
    let (Value::Object(x), Value::Object(y)) = (value(&a.style), value(&b.style)) else { return Vec::new() };
    let mut names: Vec<String> = x.keys().chain(y.keys()).filter(|k| x.get(*k) != y.get(*k)).cloned().collect();
    names.sort();
    names.dedup();
    names
}

/// Names of what the other aspects already say (where an object is, what it is bound to) and, when the text itself changed, the text.
const PLACE_KEYS: [&str; 6] = ["frame", "pts", "via", "origin", "col_w", "row_h"];
const BINDING_KEYS: [&str; 2] = ["start", "end"];
const TEXT_KEYS: [&str; 3] = ["text", "cells", "latex"];

fn without(v: &mut Value, keys: &[&str]) {
    match v {
        Value::Object(m) => {
            m.retain(|k, _| !keys.contains(&k.as_str()));
            m.values_mut().for_each(|x| without(x, keys));
        }
        Value::Array(items) => items.iter_mut().for_each(|x| without(x, keys)),
        _ => {}
    }
}

/// Does anything else differ in what the two objects are made of (arrowheads, route, label position, text formatting, code language,
/// stroke kind and pressure, image colors, table header...)? Everything that is stored is compared; the places and the bindings, and the
/// text when it changed, are left out because they have their own aspect.
fn rest_of_kind(a: &Object, b: &Object, text_changed: bool) -> bool {
    let (mut x, mut y) = (value(&a.kind), value(&b.kind));
    let mut keys: Vec<&str> = PLACE_KEYS.iter().chain(BINDING_KEYS.iter()).copied().collect();
    if text_changed {
        keys.extend(TEXT_KEYS);
    }
    without(&mut x, &keys);
    without(&mut y, &keys);
    x != y
}

fn compare(a: &Object, b: &Object, page_before: &Id, page_after: &Id) -> Option<ObjectChange> {
    let mut aspects = Vec::new();
    if kind_name(a) != kind_name(b) {
        aspects.push("kind");
    }
    let (ta, tb) = (object_text(a), object_text(b));
    let text = (ta != tb).then(|| {
        aspects.push("text");
        (ta, tb)
    });
    if position(a) != position(b) {
        aspects.push("position");
    }
    let style = changed_style(a, b);
    if !style.is_empty() {
        aspects.push("style");
    }
    if binding(a) != binding(b) {
        aspects.push("binding");
    }
    if a.group != b.group {
        aspects.push("group");
    }
    if a.locked != b.locked {
        aspects.push("locked");
    }
    if a.layer != b.layer {
        aspects.push("layer");
    }
    if a.link != b.link {
        aspects.push("link");
    }
    if a.url != b.url {
        aspects.push("url");
    }
    if page_before != page_after {
        aspects.push("page");
    }
    if !aspects.contains(&"kind") && rest_of_kind(a, b, text.is_some()) {
        aspects.push("content");
    }
    (!aspects.is_empty()).then(|| ObjectChange { id: b.id.clone(), what: describe(b), aspects, text, style })
}

fn objects_by_id(doc: &Document) -> HashMap<&Id, (&Object, &Page)> {
    let mut map = HashMap::new();
    for p in &doc.pages {
        for o in &p.objects {
            map.entry(&o.id).or_insert((o, p));
        }
    }
    map
}

/// Compares two boards: pages and objects added, removed and modified, by identifier. The view of a page (zoom, scroll) is local to the
/// person who looks and is not compared; neither is the order of the pages.
#[must_use]
pub fn diff(before: &Document, after: &Document) -> Diff {
    let mut d = Diff::default();
    if before.name != after.name {
        d.name = Some((before.name.clone(), after.name.clone()));
    }
    d.background = before.background != after.background;
    let (pa, pb): (HashMap<&Id, &Page>, HashMap<&Id, &Page>) =
        (before.pages.iter().map(|p| (&p.id, p)).collect(), after.pages.iter().map(|p| (&p.id, p)).collect());
    for p in &before.pages {
        match pb.get(&p.id) {
            None => d.pages_removed.push((p.id.clone(), p.name.clone())),
            Some(q) if q.name != p.name => d.pages_renamed.push((p.id.clone(), p.name.clone(), q.name.clone())),
            Some(_) => {}
        }
    }
    for p in &after.pages {
        if !pa.contains_key(&p.id) {
            d.pages_added.push((p.id.clone(), p.name.clone()));
        }
    }
    let (ob, oa) = (objects_by_id(before), objects_by_id(after));
    for p in &before.pages {
        for o in &p.objects {
            if !oa.contains_key(&o.id) {
                d.removed.push(ObjectRef { id: o.id.clone(), what: describe(o), page: p.id.clone() });
            }
        }
    }
    for p in &after.pages {
        for o in &p.objects {
            match ob.get(&o.id) {
                None => d.added.push(ObjectRef { id: o.id.clone(), what: describe(o), page: p.id.clone() }),
                Some((old, old_page)) => {
                    if (oa[&o.id].1.id == p.id)
                        && let Some(change) = compare(old, o, &old_page.id, &p.id)
                    {
                        d.modified.push(change);
                    }
                }
            }
        }
    }
    for p in &before.pages {
        let Some(q) = pb.get(&p.id) else { continue };
        if p.layers != q.layers {
            d.layers_changed.push(p.id.clone());
        }
        let common = |from: &Page, other: &Page| -> Vec<Id> { from.objects.iter().filter(|o| other.get(&o.id).is_some()).map(|o| o.id.clone()).collect() };
        if common(p, q) != common(q, p) {
            d.order_changed.push(p.id.clone());
        }
    }
    d
}

fn push(out: &mut String, line: &str) {
    out.push_str(line);
}

fn quote(s: &str) -> String {
    let flat = safe(&s.chars().take(60).collect::<String>());
    format!("\"{flat}{}\"", if s.chars().count() > 60 { "..." } else { "" })
}

/// The short text form: a summary line, then one line per difference.
#[must_use]
pub fn to_text(d: &Diff) -> String {
    if d.is_empty() {
        return "identical\n".to_owned();
    }
    let mut out = format!(
        "pages: +{} -{} ~{}; objects: +{} -{} ~{}\n",
        d.pages_added.len(),
        d.pages_removed.len(),
        d.pages_renamed.len(),
        d.added.len(),
        d.removed.len(),
        d.modified.len()
    );
    if let Some((a, b)) = &d.name {
        push(&mut out, &format!("~ board name {} -> {}\n", quote(a), quote(b)));
    }
    if d.background {
        out.push_str("~ background\n");
    }
    for (id, name) in &d.pages_added {
        push(&mut out, &format!("+ page {} ({})\n", quote(name), safe(&id.0)));
    }
    for (id, name) in &d.pages_removed {
        push(&mut out, &format!("- page {} ({})\n", quote(name), safe(&id.0)));
    }
    for (id, a, b) in &d.pages_renamed {
        push(&mut out, &format!("~ page {} -> {} ({})\n", quote(a), quote(b), safe(&id.0)));
    }
    for id in &d.layers_changed {
        push(&mut out, &format!("~ layers of page {}\n", safe(&id.0)));
    }
    for id in &d.order_changed {
        push(&mut out, &format!("~ stacking order of page {}\n", safe(&id.0)));
    }
    for o in &d.added {
        push(&mut out, &format!("+ {} ({})\n", o.what, safe(&o.id.0)));
    }
    for o in &d.removed {
        push(&mut out, &format!("- {} ({})\n", o.what, safe(&o.id.0)));
    }
    for c in &d.modified {
        push(&mut out, &format!("~ {} ({}): {}", c.what, safe(&c.id.0), c.aspects.join(", ")));
        if let Some((a, b)) = &c.text {
            push(&mut out, &format!(" [text {} -> {}]", quote(a), quote(b)));
        }
        if !c.style.is_empty() {
            push(&mut out, &format!(" [style {}]", c.style.join(", ")));
        }
        out.push('\n');
    }
    out
}

/// The JSON form of a diff.
#[must_use]
pub fn to_json(d: &Diff) -> String {
    let page = |(id, name): &(Id, String)| json!({ "id": id.0, "name": name });
    let object = |o: &ObjectRef| json!({ "id": o.id.0, "what": o.what, "page": o.page.0 });
    let modified: Vec<Value> = d
        .modified
        .iter()
        .map(|c| {
            let mut m = Map::new();
            m.insert("id".into(), json!(c.id.0));
            m.insert("what".into(), json!(c.what));
            m.insert("aspects".into(), json!(c.aspects));
            if let Some((a, b)) = &c.text {
                m.insert("text".into(), json!({ "before": a, "after": b }));
            }
            if !c.style.is_empty() {
                m.insert("style".into(), json!(c.style));
            }
            Value::Object(m)
        })
        .collect();
    let v = json!({
        "identical": d.is_empty(),
        "layers_changed": d.layers_changed.iter().map(|i| i.0.clone()).collect::<Vec<_>>(),
        "order_changed": d.order_changed.iter().map(|i| i.0.clone()).collect::<Vec<_>>(),
        "name": d.name.as_ref().map(|(a, b)| json!({ "before": a, "after": b })),
        "background": d.background,
        "pages": {
            "added": d.pages_added.iter().map(page).collect::<Vec<_>>(),
            "removed": d.pages_removed.iter().map(page).collect::<Vec<_>>(),
            "renamed": d.pages_renamed.iter().map(|(id, a, b)| json!({ "id": id.0, "before": a, "after": b })).collect::<Vec<_>>(),
        },
        "objects": {
            "added": d.added.iter().map(object).collect::<Vec<_>>(),
            "removed": d.removed.iter().map(object).collect::<Vec<_>>(),
            "modified": modified,
        },
    });
    serde_json::to_string_pretty(&v).unwrap_or_default()
}

/// The text form of the layout check of each page: one block per page that has issues.
#[must_use]
pub fn check_text(pages: &[(&Page, Report)]) -> String {
    let mut out = String::new();
    let mut total = 0;
    for (page, report) in pages {
        if report.issues.is_empty() {
            continue;
        }
        total += report.issues.len();
        push(&mut out, &format!("page {} ({}): {} issue(s)\n", quote(&page.name), safe(&page.id.0), report.issues.len()));
        for i in &report.issues {
            let ids: Vec<String> = i.ids.iter().map(|id| safe(&id.0)).collect();
            push(&mut out, &format!("  [{}] {}: {} ({})\n", i.severity.name(), safe(i.kind), safe(&i.message), ids.join(", ")));
        }
        if report.truncated {
            out.push_str("  (more issues were left out of this list)\n");
        }
    }
    if total == 0 {
        push(&mut out, &format!("no layout problem in {} page(s)\n", pages.len()));
    }
    out
}

/// The JSON form of the layout check of each page.
#[must_use]
pub fn check_json(pages: &[(&Page, Report)]) -> String {
    let page = |(page, report): &(&Page, Report)| {
        let issues: Vec<Value> = report
            .issues
            .iter()
            .map(|i| {
                let details: Map<String, Value> = i.details.iter().map(|(k, v)| ((*k).to_owned(), v.clone())).collect();
                json!({ "kind": i.kind, "severity": i.severity.name(), "message": i.message, "ids": i.ids.iter().map(|id| id.0.clone()).collect::<Vec<_>>(), "details": details })
            })
            .collect();
        json!({ "id": page.id.0, "name": page.name, "ok": report.issues.is_empty(), "truncated": report.truncated, "issues": issues })
    };
    let ok = pages.iter().all(|(_, r)| r.issues.is_empty());
    serde_json::to_string_pretty(&json!({ "ok": ok, "pages": pages.iter().map(page).collect::<Vec<_>>() })).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::Frame;
    use crate::model::BoxGeom;
    use crate::style::Style;
    use crate::{Align, Label};

    fn shape(text: &str, x: f64) -> Object {
        Object::new_box(BoxGeom::Rect, Frame::new(x, 0.0, 100.0, 50.0), Style::default(), Label::new(text, 18.0, Align::Center))
    }

    fn board() -> Document {
        let mut d = Document::new("Plan");
        d.pages[0].objects = vec![shape("A", 0.0), shape("B", 300.0)];
        d
    }

    #[test]
    fn identical_boards_have_no_difference_and_the_view_does_not_count() {
        let a = board();
        let mut b = a.clone();
        b.pages[0].view = crate::model::View { x: 10.0, y: 20.0, zoom: 3.0 };
        assert!(diff(&a, &b).is_empty());
        assert_eq!(to_text(&diff(&a, &b)), "identical\n");
        assert!(to_json(&diff(&a, &b)).contains("\"identical\": true"));
    }

    #[test]
    fn pages_and_objects_added_removed_and_modified_are_found_by_id() {
        let a = board();
        let mut b = a.clone();
        b.name = "Plan 2".to_owned();
        let moved = b.pages[0].objects[0].id.clone();
        b.pages[0].objects.remove(1);
        if let Kind::Box(x) = &mut b.pages[0].objects[0].kind {
            x.frame.x += 40.0;
            x.label.text = crate::RichText::plain("A2");
        }
        b.pages[0].objects[0].style.width = 5.0;
        b.pages[0].objects[0].locked = true;
        b.pages[0].objects.push(shape("C", 600.0));
        b.pages.push(Page::new("Detail"));
        let d = diff(&a, &b);
        assert_eq!(d.name, Some(("Plan".to_owned(), "Plan 2".to_owned())));
        assert_eq!((d.pages_added.len(), d.pages_removed.len(), d.added.len(), d.removed.len(), d.modified.len()), (1, 0, 1, 1, 1));
        let m = &d.modified[0];
        assert_eq!(m.id, moved);
        assert_eq!(m.aspects, ["text", "position", "style", "locked"]);
        assert_eq!(m.text, Some(("A".to_owned(), "A2".to_owned())));
        assert!(m.style.contains(&"width".to_owned()), "{:?}", m.style);
        let text = to_text(&d);
        assert!(text.starts_with("pages: +1 -0 ~0; objects: +1 -1 ~1\n"), "{text}");
        assert!(text.contains("~ box \"A2\"") && text.contains("[text \"A\" -> \"A2\"]"), "{text}");
        let json = to_json(&d);
        assert!(json.contains("\"identical\": false") && json.contains("\"aspects\""), "{json}");
    }

    #[test]
    fn bindings_links_pages_of_objects_and_renamed_pages_are_noticed() {
        use crate::connector::{Connector, End};
        let mut a = board();
        let (x, y) = (a.pages[0].objects[0].id.clone(), a.pages[0].objects[1].id.clone());
        let conn = Object::new(Kind::Connector(Connector::new(End::bound(x.clone()), End::bound(y.clone()))), Style::default());
        let cid = conn.id.clone();
        a.pages[0].objects.push(conn);
        let mut b = a.clone();
        if let Some(Kind::Connector(c)) = b.pages[0].objects.iter_mut().find(|o| o.id == cid).map(|o| &mut o.kind) {
            c.end = End::bound(x.clone());
        }
        b.pages[0].name = "Renamed".to_owned();
        let d = diff(&a, &b);
        assert_eq!(d.pages_renamed.len(), 1);
        assert_eq!(d.modified.len(), 1);
        assert_eq!(d.modified[0].aspects, ["binding"]);
        // an object moved to another page is reported as modified, on the page it is now
        let mut c = a.clone();
        c.pages.push(Page::new("Other"));
        let obj = c.pages[0].objects.remove(0);
        c.pages[1].objects.push(obj);
        let moved = diff(&a, &c);
        assert!(moved.modified.iter().any(|m| m.id == x && m.aspects.contains(&"page")), "{moved:?}");
    }

    #[test]
    fn hostile_text_is_printed_on_one_line_and_escaped_in_json() {
        let a = board();
        let mut b = a.clone();
        if let Kind::Box(x) = &mut b.pages[0].objects[0].kind {
            x.label.text = crate::RichText::plain("line\none \"quoted\" \u{7} end");
        }
        let d = diff(&a, &b);
        let text = to_text(&d);
        assert_eq!(text.lines().count(), 2, "{text}");
        let json = to_json(&d);
        assert!(json.contains("\\n") && json.contains("\\\"quoted\\\""), "{json}");
    }

    fn rich_board() -> Document {
        use crate::connector::{Connector, End};
        let mut d = board();
        let (a, b) = (d.pages[0].objects[0].id.clone(), d.pages[0].objects[1].id.clone());
        let mut c = Connector::new(End::bound(a), End::bound(b));
        c.label = Some(Label::new("go", 15.0, Align::Center));
        let objects = &mut d.pages[0].objects;
        objects.push(Object::new(Kind::Connector(c), Style::default()));
        objects.push(Object::new_pen(vec![crate::geom::Pt::new(0.0, 0.0), crate::geom::Pt::new(9.0, 9.0)], false, Style::default()));
        objects.push(Object::new(
            Kind::Image(crate::model::ImageObj {
                frame: Frame::new(0.0, 300.0, 50.0, 50.0),
                asset: Id::from("img"),
                latex: None,
                mono: false,
                recolor: Vec::new(),
            }),
            Style::default(),
        ));
        objects.push(Object::new(Kind::Table(crate::model::Table::new(crate::geom::Pt::new(0.0, 500.0), 2, 2)), Style::default()));
        objects.push(shape("code", 600.0));
        d
    }

    #[test]
    fn every_kind_of_change_to_an_object_is_noticed() {
        use crate::connector::{Arrowhead, Route};
        type Change = fn(&mut Object);
        let cases: [(&str, Change); 14] = [
            ("arrowhead", |o| {
                if let Kind::Connector(c) = &mut o.kind {
                    c.head_start = Arrowhead::Triangle;
                }
            }),
            ("route", |o| {
                if let Kind::Connector(c) = &mut o.kind {
                    c.route = Route::Curve;
                }
            }),
            ("label position", |o| {
                if let Kind::Connector(c) = &mut o.kind {
                    c.label_pos = Some(0.2);
                }
            }),
            ("label offset", |o| {
                if let Kind::Connector(c) = &mut o.kind {
                    c.label_offset = 12.0;
                }
            }),
            ("text formatting", |o| {
                if let Kind::Box(b) = &mut o.kind {
                    b.label.text.toggle(0, 1, |s| s.bold, |s, v| s.bold = v);
                }
            }),
            ("font size", |o| {
                if let Kind::Box(b) = &mut o.kind {
                    b.label.size += 4.0;
                }
            }),
            ("code language", |o| {
                if let Kind::Box(b) = &mut o.kind {
                    b.lang = Some(crate::highlight::Lang::Rust);
                }
            }),
            ("stroke kind", |o| {
                if let Kind::Pen(p) = &mut o.kind {
                    p.highlighter = true;
                }
            }),
            ("stroke pressure", |o| {
                if let Kind::Pen(p) = &mut o.kind {
                    p.pressures = Some(std::sync::Arc::new(vec![0.2, 0.9]));
                }
            }),
            ("stroke head", |o| {
                if let Kind::Pen(p) = &mut o.kind {
                    p.head_end = Arrowhead::Triangle;
                }
            }),
            ("image recolor", |o| {
                if let Kind::Image(i) = &mut o.kind {
                    i.recolor = vec![(crate::style::Color::rgb(1, 2, 3), crate::style::Color::rgb(4, 5, 6))];
                }
            }),
            ("image asset", |o| {
                if let Kind::Image(i) = &mut o.kind {
                    i.asset = Id::from("other");
                }
            }),
            ("table header", |o| {
                if let Kind::Table(t) = &mut o.kind {
                    t.header = !t.header;
                }
            }),
            ("table font size", |o| {
                if let Kind::Table(t) = &mut o.kind {
                    t.size += 2.0;
                }
            }),
        ];
        for (name, change) in cases {
            let before = rich_board();
            // the right object: the one of the kind the case is about
            let wanted = |o: &Object| match name {
                n if n.starts_with("arrowhead") || n.starts_with("route") || n.starts_with("label ") => matches!(o.kind, Kind::Connector(_)),
                n if n.starts_with("stroke") => matches!(o.kind, Kind::Pen(_)),
                n if n.starts_with("image") => matches!(o.kind, Kind::Image(_)),
                n if n.starts_with("table") => matches!(o.kind, Kind::Table(_)),
                "code language" => matches!(&o.kind, Kind::Box(b) if b.label.text.to_plain() == "code"),
                _ => matches!(&o.kind, Kind::Box(b) if b.label.text.to_plain() == "A"),
            };
            let target = before.pages[0].objects.iter().position(wanted).expect(name);
            let mut after = before.clone();
            change(&mut after.pages[0].objects[target]);
            let d = diff(&before, &after);
            assert!(!d.is_empty(), "{name}: the difference was not noticed");
            assert_eq!(d.modified.len(), 1, "{name}: {d:?}");
            assert_eq!(d.modified[0].id, before.pages[0].objects[target].id, "{name}");
            assert!(to_json(&d).contains("\"identical\": false"), "{name}");
        }
    }

    #[test]
    fn a_web_address_is_compared() {
        let before = rich_board();
        let mut after = before.clone();
        after.pages[0].objects[0].url = Some("https://example.com/".to_owned());
        let d = diff(&before, &after);
        assert_eq!(d.modified.len(), 1, "{d:?}");
        assert_eq!(d.modified[0].aspects, ["url"]);
        let mut changed = after.clone();
        changed.pages[0].objects[0].url = Some("https://example.org/".to_owned());
        assert!(!diff(&after, &changed).is_empty(), "another address");
    }

    #[test]
    fn layers_and_the_stacking_order_are_compared() {
        let before = rich_board();
        let mut hidden = before.clone();
        hidden.pages[0].layers[0].visible = false;
        assert!(!diff(&before, &hidden).is_empty(), "a hidden layer");
        let mut locked = before.clone();
        locked.pages[0].layers[0].locked = true;
        assert!(!diff(&before, &locked).is_empty(), "a locked layer");
        let mut renamed = before.clone();
        renamed.pages[0].layers[0].name = "Other".to_owned();
        assert!(!diff(&before, &renamed).is_empty(), "a renamed layer");
        let mut more = before.clone();
        more.pages[0].layers.push(crate::model::Layer { id: Id::from("two"), name: "Two".into(), visible: true, locked: false });
        assert!(!diff(&before, &more).is_empty(), "a new layer");
        let mut reordered = before.clone();
        reordered.pages[0].objects.swap(0, 1);
        let d = diff(&before, &reordered);
        assert!(!d.is_empty(), "the stacking order");
        assert!(to_text(&d).contains("stacking order"), "{}", to_text(&d));
        // an object added on top does not make the others look reordered
        let mut added = before.clone();
        added.pages[0].objects.push(shape("new", 900.0));
        assert!(diff(&before, &added).order_changed.is_empty());
    }

    #[test]
    fn control_characters_never_reach_the_text_output() {
        let before = board();
        let mut after = before.clone();
        after.name = "\u{1b}[31mred\u{7}".to_owned();
        after.pages[0].name = "pa\u{1b}ge".to_owned();
        after.pages[0].objects.push(shape("\u{1b}]0;title\u{7}x\r\ny", 900.0));
        let text = to_text(&diff(&before, &after));
        assert!(!text.chars().any(|c| c.is_control() && c != '\n'), "{text:?}");
        assert!(text.contains("red") && text.contains('x'), "{text}");
    }
}
