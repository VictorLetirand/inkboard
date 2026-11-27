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
    /// The aspects that differ: `kind`, `text`, `position`, `style`, `binding`, `group`, `locked`, `layer`, `link`, `page`.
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
    let shown: String = text.chars().take(30).collect::<String>().replace('\n', " ");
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

/// The text an object carries: its label, the cells of a table, the label of an arrow, the source of a formula.
fn object_text(o: &Object) -> String {
    match &o.kind {
        Kind::Box(b) => b.label.text.to_plain(),
        Kind::Connector(c) => c.label.as_ref().map(|l| l.text.to_plain()).unwrap_or_default(),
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
    if page_before != page_after {
        aspects.push("page");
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
    d
}

fn push(out: &mut String, line: &str) {
    out.push_str(line);
}

fn quote(s: &str) -> String {
    let flat: String = s.chars().take(60).map(|c| if c.is_control() { ' ' } else { c }).collect();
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
        push(&mut out, &format!("+ page {} ({})\n", quote(name), id.0));
    }
    for (id, name) in &d.pages_removed {
        push(&mut out, &format!("- page {} ({})\n", quote(name), id.0));
    }
    for (id, a, b) in &d.pages_renamed {
        push(&mut out, &format!("~ page {} -> {} ({})\n", quote(a), quote(b), id.0));
    }
    for o in &d.added {
        push(&mut out, &format!("+ {} ({})\n", o.what, o.id.0));
    }
    for o in &d.removed {
        push(&mut out, &format!("- {} ({})\n", o.what, o.id.0));
    }
    for c in &d.modified {
        push(&mut out, &format!("~ {} ({}): {}", c.what, c.id.0, c.aspects.join(", ")));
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
        push(&mut out, &format!("page {} ({}): {} issue(s)\n", quote(&page.name), page.id.0, report.issues.len()));
        for i in &report.issues {
            let ids: Vec<&str> = i.ids.iter().map(|id| id.0.as_str()).collect();
            push(&mut out, &format!("  [{}] {}: {} ({})\n", i.severity.name(), i.kind, i.message, ids.join(", ")));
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
}
