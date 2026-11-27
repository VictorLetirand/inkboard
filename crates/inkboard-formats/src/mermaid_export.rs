//! Mermaid export: a page becomes a `flowchart`.
//!
//! The shapes become nodes, the arrows bound to shapes become links (with their labels and heads), and the frames that hold shapes
//! become `subgraph`s. The result is a pure function of the page: the same page always gives the same text. What a flowchart cannot say
//! (freehand strokes, images, tables, arrows that are not bound at both ends) is counted in [`Skipped`], never lost without a trace.
//! Every text is escaped with Mermaid's own entities, so that the output can be imported again (see [`crate::mermaid`]).

use inkboard_core::geom::{Pt, Rect};
use inkboard_core::{Arrowhead, BoxGeom, Dash, End, Id, Kind, Object, Page};
use std::collections::HashMap;

/// What was left out of the diagram.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Skipped {
    /// Freehand strokes.
    pub freehand: usize,
    pub images: usize,
    pub tables: usize,
    /// Arrows that are not bound to a shape at both ends (or to something that is not a shape).
    pub unlinked_arrows: usize,
    /// Objects on hidden layers.
    pub hidden: usize,
}

impl Skipped {
    #[must_use]
    pub fn total(&self) -> usize {
        self.freehand + self.images + self.tables + self.unlinked_arrows + self.hidden
    }

    /// "3 freehand strokes, 1 image": what to tell the user (empty when nothing was skipped).
    #[must_use]
    pub fn summary(&self) -> String {
        let plural = |n: usize, one: &str, many: &str| format!("{n} {}", if n == 1 { one } else { many });
        [
            (self.freehand, "freehand stroke", "freehand strokes"),
            (self.images, "image", "images"),
            (self.tables, "table", "tables"),
            (self.unlinked_arrows, "arrow not linked to two shapes", "arrows not linked to two shapes"),
            (self.hidden, "object on a hidden layer", "objects on hidden layers"),
        ]
        .iter()
        .filter(|(n, _, _)| *n > 0)
        .map(|(n, one, many)| plural(*n, one, many))
        .collect::<Vec<_>>()
        .join(", ")
    }
}

/// The result of [`export`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Export {
    pub text: String,
    pub nodes: usize,
    pub links: usize,
    pub subgraphs: usize,
    /// Shapes Mermaid has no equivalent for (triangles), written as rectangles.
    pub approximated: usize,
    pub skipped: Skipped,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NodeShape {
    Rect,
    Round,
    Stadium,
    Circle,
    Diamond,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FlowNode {
    pub label: String,
    pub shape: NodeShape,
    /// Index of the subgraph that holds it.
    pub sub: Option<usize>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FlowSub {
    pub title: String,
    pub parent: Option<usize>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Ref {
    Node(usize),
    Sub(usize),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Stroke {
    Solid,
    Dashed,
    Thick,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FlowLink {
    pub from: Ref,
    pub to: Ref,
    pub label: String,
    pub start: bool,
    pub end: bool,
    pub stroke: Stroke,
}

/// What a page says as a flowchart, before it is written as text.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Flowchart {
    pub nodes: Vec<FlowNode>,
    pub subs: Vec<FlowSub>,
    pub links: Vec<FlowLink>,
    pub left_to_right: bool,
}

/// A text of the board as a single Mermaid label: lines kept (they become `<br/>` when written), other control characters dropped,
/// the ends trimmed.
fn normalize(text: &str) -> String {
    let unified = text.replace("\r\n", "\n").replace('\r', "\n");
    let kept: String = unified
        .chars()
        .filter_map(|c| {
            if c == '\n' {
                Some('\n')
            } else if c == '\t' {
                Some(' ')
            } else if c.is_control() {
                None
            } else {
                Some(c)
            }
        })
        .collect();
    kept.trim().to_owned()
}

fn area(r: &Rect) -> f64 {
    r.w * r.h
}

/// The Mermaid text of a label: quoted, with the characters that mean something to Mermaid written as its entities (`#quot;`, `#35;`...).
fn escape(label: &str) -> String {
    let mut out = String::with_capacity(label.len() + 2);
    for c in label.chars() {
        match c {
            '#' => out.push_str("#35;"),
            '%' => out.push_str("#37;"),
            '&' => out.push_str("#amp;"),
            '"' => out.push_str("#quot;"),
            '<' => out.push_str("#lt;"),
            '>' => out.push_str("#gt;"),
            '|' => out.push_str("#124;"),
            ';' => out.push_str("#59;"),
            '\n' => out.push_str("<br/>"),
            c => out.push(c),
        }
    }
    out
}

/// Reads the page as a flowchart, with what it could not carry and the number of shapes that were approximated.
#[allow(clippy::too_many_lines, reason = "one flat pass over the page: frames, titles, nodes, links")]
pub(crate) fn analyze(page: &Page) -> (Flowchart, Skipped, usize) {
    let mut skipped = Skipped::default();
    let mut visible: Vec<&Object> = Vec::new();
    for o in &page.objects {
        if page.is_visible(o) {
            visible.push(o);
        } else {
            skipped.hidden += 1;
        }
    }
    // frames: empty rectangles that hold other shapes
    let boxes: Vec<(&Object, &inkboard_core::BoxObj, Rect)> =
        visible.iter().filter_map(|o| if let Kind::Box(b) = &o.kind { Some((*o, b, b.frame.aabb())) } else { None }).collect();
    let holds = |outer: &Rect, other: &Rect| outer.contains_rect(other) && area(other) < area(outer) - 1e-6;
    let frames: Vec<usize> = (0..boxes.len())
        .filter(|&i| {
            let (_, b, r) = &boxes[i];
            b.geom == BoxGeom::Rect
                && b.label.text.to_plain().trim().is_empty()
                && boxes.iter().enumerate().any(|(j, (_, other, ro))| j != i && other.geom != BoxGeom::Text && holds(r, ro))
        })
        .collect();
    let smallest_frame_holding = |r: &Rect, except: Option<usize>| -> Option<usize> {
        frames.iter().copied().filter(|&f| Some(f) != except && holds(&boxes[f].2, r)).min_by(|&a, &b| area(&boxes[a].2).total_cmp(&area(&boxes[b].2)))
    };
    let mut flow = Flowchart::default();
    // subgraphs, outer ones first so that parents come before their children
    let mut frame_order = frames.clone();
    frame_order.sort_by(|&a, &b| area(&boxes[b].2).total_cmp(&area(&boxes[a].2)).then(a.cmp(&b)));
    let sub_of_frame: HashMap<usize, usize> = frame_order.iter().enumerate().map(|(k, &f)| (f, k)).collect();
    for &f in &frame_order {
        let parent = smallest_frame_holding(&boxes[f].2, Some(f)).and_then(|p| sub_of_frame.get(&p).copied());
        flow.subs.push(FlowSub { title: String::new(), parent });
    }
    // titles: the free text near the top of a frame
    let mut texts: Vec<usize> = (0..boxes.len()).filter(|&i| boxes[i].1.geom == BoxGeom::Text).collect();
    texts.sort_by(|&a, &b| boxes[a].2.y.total_cmp(&boxes[b].2.y).then(boxes[a].2.x.total_cmp(&boxes[b].2.x)).then(a.cmp(&b)));
    let linked: std::collections::HashSet<&Id> = visible
        .iter()
        .filter_map(|o| if let Kind::Connector(c) = &o.kind { Some([c.start.target(), c.end.target()]) } else { None })
        .flatten()
        .flatten()
        .collect();
    let mut titled = vec![false; flow.subs.len()];
    let mut is_title = vec![false; boxes.len()];
    for &t in texts.iter().filter(|&&t| !linked.contains(&boxes[t].0.id)) {
        // a title may be wider than its frame: it belongs to the smallest frame that holds its top left corner
        let corner = Pt::new(boxes[t].2.x, boxes[t].2.y);
        let Some(f) = frames.iter().copied().filter(|&f| boxes[f].2.contains(corner)).min_by(|&a, &b| area(&boxes[a].2).total_cmp(&area(&boxes[b].2))) else {
            continue;
        };
        let k = sub_of_frame[&f];
        if !titled[k] && boxes[t].2.y - boxes[f].2.y <= TITLE_BAND {
            titled[k] = true;
            is_title[t] = true;
            flow.subs[k].title = normalize(&boxes[t].1.label.text.to_plain());
        }
    }
    // nodes: every other shape and text
    let mut refs: HashMap<Id, Ref> = HashMap::new();
    let mut approximated = 0;
    for (&f, &k) in &sub_of_frame {
        refs.insert(boxes[f].0.id.clone(), Ref::Sub(k));
    }
    let mut points: Vec<Rect> = Vec::new();
    for (i, (o, b, r)) in boxes.iter().enumerate() {
        if sub_of_frame.contains_key(&i) || is_title[i] {
            continue;
        }
        let shape = match b.geom {
            BoxGeom::Ellipse => NodeShape::Circle,
            BoxGeom::Diamond => NodeShape::Diamond,
            _ if o.style.roundness >= 0.9 => NodeShape::Stadium,
            _ if o.style.roundness >= 0.3 => NodeShape::Round,
            _ => NodeShape::Rect,
        };
        if b.geom == BoxGeom::Triangle {
            approximated += 1;
        }
        let sub = smallest_frame_holding(r, Some(i)).and_then(|f| sub_of_frame.get(&f).copied());
        refs.insert(o.id.clone(), Ref::Node(flow.nodes.len()));
        flow.nodes.push(FlowNode { label: normalize(&b.label.text.to_plain()), shape, sub });
        points.push(*r);
    }
    for o in &visible {
        match &o.kind {
            Kind::Pen(_) => skipped.freehand += 1,
            Kind::Image(_) => skipped.images += 1,
            Kind::Table(_) => skipped.tables += 1,
            Kind::Box(_) => {}
            Kind::Connector(c) => {
                let end_ref = |e: &End| e.target().and_then(|id| refs.get(id)).copied();
                let (Some(from), Some(to)) = (end_ref(&c.start), end_ref(&c.end)) else {
                    skipped.unlinked_arrows += 1;
                    continue;
                };
                // an arrow with a head at its start only is written forward
                let (from, to, start, end) = if c.head_start != Arrowhead::None && c.head_end == Arrowhead::None {
                    (to, from, false, true)
                } else {
                    (from, to, c.head_start != Arrowhead::None, c.head_end != Arrowhead::None)
                };
                flow.links.push(FlowLink {
                    from,
                    to,
                    label: c.label.as_ref().map(|l| normalize(&l.text.to_plain())).unwrap_or_default(),
                    start,
                    end,
                    stroke: if o.style.width >= THICK_FROM {
                        Stroke::Thick
                    } else if o.style.dash != Dash::Solid {
                        Stroke::Dashed
                    } else {
                        Stroke::Solid
                    },
                });
            }
        }
    }
    if let Some(all) = points.iter().copied().reduce(|a, b| a.union(&b)) {
        flow.left_to_right = all.w > all.h * 1.4;
    }
    (flow, skipped, approximated)
}

/// How far below the top of a frame its title text may start.
const TITLE_BAND: f64 = 60.0;
/// Stroke width from which an arrow is a thick one (`==>`).
const THICK_FROM: f64 = 4.0;

/// A label written between the quotes; a text that is empty is written as a space, since `""` is not read the same everywhere.
fn quoted(label: &str) -> String {
    if label.is_empty() { " ".to_owned() } else { escape(label) }
}

fn node_text(i: usize, n: &FlowNode) -> String {
    let label = quoted(&n.label);
    let (open, close) = match n.shape {
        NodeShape::Rect => ("[", "]"),
        NodeShape::Round => ("(", ")"),
        NodeShape::Stadium => ("([", "])"),
        NodeShape::Circle => ("((", "))"),
        NodeShape::Diamond => ("{", "}"),
    };
    format!("n{}{open}\"{label}\"{close}", i + 1)
}

fn ref_id(r: Ref) -> String {
    match r {
        Ref::Node(i) => format!("n{}", i + 1),
        Ref::Sub(i) => format!("s{}", i + 1),
    }
}

fn link_text(l: &FlowLink) -> String {
    let (start, end) = (if l.start { "<" } else { "" }, if l.end { ">" } else { "" });
    let arrow = match (l.stroke, l.end) {
        (Stroke::Solid, true) => format!("{start}-->"),
        (Stroke::Solid, false) => format!("{start}---"),
        (Stroke::Thick, true) => format!("{start}==>"),
        (Stroke::Thick, false) => format!("{start}==="),
        (Stroke::Dashed, _) => format!("{start}-.-{end}"),
    };
    let label = if l.label.is_empty() { String::new() } else { format!("|\"{}\"|", escape(&l.label)) };
    format!("{} {arrow}{label} {}", ref_id(l.from), ref_id(l.to))
}

fn write_sub(flow: &Flowchart, k: usize, depth: usize, out: &mut Vec<String>) {
    let pad = "    ".repeat(depth);
    out.push(format!("{pad}subgraph s{}[\"{}\"]", k + 1, quoted(&flow.subs[k].title)));
    for (i, n) in flow.nodes.iter().enumerate().filter(|(_, n)| n.sub == Some(k)) {
        out.push(format!("{pad}    {}", node_text(i, n)));
    }
    for child in (0..flow.subs.len()).filter(|&c| flow.subs[c].parent == Some(k)) {
        write_sub(flow, child, depth + 1, out);
    }
    out.push(format!("{pad}end"));
}

pub(crate) fn render(flow: &Flowchart) -> String {
    let mut lines = vec![format!("flowchart {}", if flow.left_to_right { "LR" } else { "TD" })];
    for (i, n) in flow.nodes.iter().enumerate().filter(|(_, n)| n.sub.is_none()) {
        lines.push(format!("    {}", node_text(i, n)));
    }
    for k in (0..flow.subs.len()).filter(|&k| flow.subs[k].parent.is_none()) {
        write_sub(flow, k, 1, &mut lines);
    }
    for l in &flow.links {
        lines.push(format!("    {}", link_text(l)));
    }
    let mut text = lines.join("\n");
    text.push('\n');
    text
}

/// Writes a page as a Mermaid `flowchart`.
#[must_use]
pub fn export(page: &Page) -> Export {
    let (flow, skipped, approximated) = analyze(page);
    Export { text: render(&flow), nodes: flow.nodes.len(), links: flow.links.len(), subgraphs: flow.subs.len(), approximated, skipped }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mermaid::to_objects;
    use inkboard_core::text::ApproxMeasurer;
    use inkboard_core::{Align, Connector, Frame, Label, Style};

    fn shape(page: &mut Page, geom: BoxGeom, x: f64, y: f64, w: f64, h: f64, text: &str) -> Id {
        let o = Object::new_box(geom, Frame::new(x, y, w, h), Style::default(), Label::new(text, 18.0, Align::Center));
        let id = o.id.clone();
        page.objects.push(o);
        id
    }

    fn link(page: &mut Page, a: &Id, b: &Id, text: &str) -> Id {
        let mut c = Connector::new(End::bound(a.clone()), End::bound(b.clone()));
        c.head_end = Arrowhead::Triangle;
        if !text.is_empty() {
            c.label = Some(Label::new(text, 15.0, Align::Center));
        }
        let o = Object::new(Kind::Connector(c), Style::default());
        let id = o.id.clone();
        page.objects.push(o);
        id
    }

    fn page_of(src: &str) -> Page {
        let mut p = Page::new("p");
        p.objects = to_objects(src, &ApproxMeasurer).expect("a diagram");
        p
    }

    #[test]
    fn a_small_page_gives_exactly_this_flowchart() {
        let mut p = Page::new("p");
        let a = shape(&mut p, BoxGeom::Rect, 0.0, 0.0, 120.0, 60.0, "Start");
        let b = shape(&mut p, BoxGeom::Diamond, 0.0, 200.0, 120.0, 80.0, "Ok?");
        let c = shape(&mut p, BoxGeom::Ellipse, 300.0, 200.0, 120.0, 80.0, "Done");
        link(&mut p, &a, &b, "");
        link(&mut p, &b, &c, "yes");
        let out = export(&p);
        assert_eq!(out.text, "flowchart LR\n    n1[\"Start\"]\n    n2{\"Ok?\"}\n    n3((\"Done\"))\n    n1 --> n2\n    n2 -->|\"yes\"| n3\n");
        assert_eq!((out.nodes, out.links, out.subgraphs, out.skipped.total()), (3, 2, 0, 0));
        // the same page always gives the same text
        assert_eq!(export(&p).text, out.text);
    }

    #[test]
    fn frames_with_shapes_become_subgraphs_with_their_title_and_nest() {
        let src = "flowchart TD\n  subgraph one[\"Front end\"]\n    a[\"Web\"] --> b[\"API\"]\n    subgraph two[\"Inner\"]\n      c[\"Cache\"]\n    end\n  end\n  b --> d[\"Store\"]\n  d --> one\n";
        let p = page_of(src);
        let (flow, skipped, _) = analyze(&p);
        assert_eq!(skipped.total(), 0);
        let titles: Vec<&str> = flow.subs.iter().map(|s| s.title.as_str()).collect();
        assert_eq!(titles, ["Front end", "Inner"]);
        assert_eq!(flow.subs[1].parent, Some(0));
        let member = |label: &str| flow.nodes.iter().find(|n| n.label == label).and_then(|n| n.sub);
        assert_eq!((member("Web"), member("API"), member("Cache"), member("Store")), (Some(0), Some(0), Some(1), None));
        // a link that ends on the frame stays a link to the subgraph
        assert!(flow.links.iter().any(|l| matches!(l.to, Ref::Sub(0))));
    }

    #[test]
    fn what_a_flowchart_cannot_say_is_counted() {
        let mut p = Page::new("p");
        let a = shape(&mut p, BoxGeom::Rect, 0.0, 0.0, 100.0, 50.0, "A");
        let b = shape(&mut p, BoxGeom::Triangle, 300.0, 0.0, 100.0, 50.0, "B");
        link(&mut p, &a, &b, "");
        p.objects.push(Object::new_pen(vec![Pt::new(0.0, 0.0), Pt::new(5.0, 5.0)], false, Style::default()));
        p.objects.push(Object::new_pen(vec![Pt::new(0.0, 0.0), Pt::new(9.0, 5.0)], false, Style::default()));
        p.objects.push(Object::new(Kind::Table(inkboard_core::Table::new(Pt::new(0.0, 300.0), 2, 2)), Style::default()));
        p.objects.push(Object::new(Kind::Connector(Connector::new(End::bound(a), End::free(Pt::new(9.0, 9.0)))), Style::default()));
        let out = export(&p);
        assert_eq!(out.skipped, Skipped { freehand: 2, tables: 1, unlinked_arrows: 1, ..Skipped::default() });
        assert_eq!(out.skipped.summary(), "2 freehand strokes, 1 table, 1 arrow not linked to two shapes");
        assert_eq!((out.nodes, out.links, out.approximated), (2, 1, 1));
        let mut hidden = p.clone();
        hidden.layers[0].visible = false;
        assert_eq!(export(&hidden).skipped.hidden, hidden.objects.len());
    }

    #[test]
    fn hostile_texts_are_escaped_and_come_back_unchanged() {
        let texts = [
            "say \"hi\"",
            "a; b",
            "x[1] <b>bold</b> & more",
            "end",
            "graph TD",
            "subgraph x",
            "a|b",
            "#35; and #quot;",
            "line one\nline two",
            "-->",
            "}}",
            "\\",
            "%% comment",
        ];
        let mut p = Page::new("p");
        let ids: Vec<Id> =
            texts.iter().enumerate().map(|(i, t)| shape(&mut p, BoxGeom::Rect, (i % 4) as f64 * 200.0, (i / 4) as f64 * 150.0, 120.0, 60.0, t)).collect();
        for pair in ids.windows(2) {
            link(&mut p, &pair[0], &pair[1], "to: \"next\"; |ok|");
        }
        let out = export(&p);
        let back = page_of(&out.text);
        let (before, _, _) = analyze(&p);
        let (after, _, _) = analyze(&back);
        assert_eq!(after.nodes.iter().map(|n| n.label.clone()).collect::<Vec<_>>(), before.nodes.iter().map(|n| n.label.clone()).collect::<Vec<_>>());
        assert!(after.links.iter().all(|l| l.label == "to: \"next\"; |ok|"), "{:?}", after.links);
        assert_eq!(after.links.len(), before.links.len());
    }

    #[test]
    fn export_then_import_keeps_nodes_links_labels_and_subgraphs() {
        let src = "flowchart LR\n  a([\"Start\"]) -->|\"go\"| b{\"Choice\"}\n  b -.->|\"no\"| c((\"End\"))\n  b ==> d[\"Other\"]\n  subgraph grp[\"Group\"]\n    d --- e(\"Inside\")\n  end\n  e <--> a\n";
        let p1 = page_of(src);
        let (flow1, s1, _) = analyze(&p1);
        assert_eq!(s1.total(), 0);
        let out = export(&p1);
        let p2 = page_of(&out.text);
        let (flow2, s2, _) = analyze(&p2);
        assert_eq!(s2.total(), 0);
        let key = |f: &Flowchart| {
            let name = |r: Ref| match r {
                Ref::Node(i) => format!("node:{}", f.nodes[i].label),
                Ref::Sub(i) => format!("sub:{}", f.subs[i].title),
            };
            let mut nodes: Vec<String> = f.nodes.iter().map(|n| format!("{}|{:?}|{:?}", n.label, n.shape, n.sub.map(|s| f.subs[s].title.clone()))).collect();
            nodes.sort();
            let mut links: Vec<String> =
                f.links.iter().map(|l| format!("{}>{}|{}|{}{}|{:?}", name(l.from), name(l.to), l.label, l.start, l.end, l.stroke)).collect();
            links.sort();
            (nodes, links, f.subs.iter().map(|s| s.title.clone()).collect::<Vec<_>>())
        };
        assert_eq!(key(&flow1), key(&flow2));
        assert_eq!(flow2.nodes.len(), 5);
        assert_eq!(flow2.links.len(), 5);
        // writing it again gives the same text
        assert_eq!(export(&p2).text, out.text);
    }

    #[test]
    fn an_arrow_with_a_head_at_its_start_only_is_written_forward() {
        let mut p = Page::new("p");
        let a = shape(&mut p, BoxGeom::Rect, 0.0, 0.0, 120.0, 60.0, "A");
        let b = shape(&mut p, BoxGeom::Rect, 300.0, 0.0, 120.0, 60.0, "B");
        let id = link(&mut p, &a, &b, "back");
        if let Some(Kind::Connector(c)) = p.objects.iter_mut().find(|o| o.id == id).map(|o| &mut o.kind) {
            c.head_start = Arrowhead::Triangle;
            c.head_end = Arrowhead::None;
        }
        let text = export(&p).text;
        assert!(text.contains("n2 -->|\"back\"| n1"), "{text}");
        assert!(!text.contains("<--"), "{text}");
    }

    #[test]
    fn a_shape_without_text_and_a_frame_without_title_are_not_written_empty() {
        let mut p = Page::new("p");
        shape(&mut p, BoxGeom::Rect, 0.0, 0.0, 400.0, 300.0, "");
        shape(&mut p, BoxGeom::Rect, 50.0, 100.0, 100.0, 60.0, "");
        let text = export(&p).text;
        assert!(!text.contains("\"\""), "{text}");
        assert!(text.contains("subgraph s1[\" \"]") && text.contains("n1[\" \"]"), "{text}");
        // and it comes back as the same two nodes, without text
        let back = page_of(&text);
        let (flow, _, _) = analyze(&back);
        assert_eq!((flow.nodes.len(), flow.subs.len()), (1, 1));
        assert!(flow.nodes[0].label.is_empty() && flow.subs[0].title.is_empty(), "{flow:?}");
    }

    #[test]
    fn a_free_text_that_has_arrows_stays_a_node_even_near_the_top_of_a_frame() {
        let mut p = Page::new("p");
        shape(&mut p, BoxGeom::Rect, 0.0, 0.0, 500.0, 300.0, "");
        let inside = shape(&mut p, BoxGeom::Rect, 50.0, 150.0, 100.0, 60.0, "Inside");
        let note = shape(&mut p, BoxGeom::Text, 20.0, 10.0, 120.0, 30.0, "Linked note");
        link(&mut p, &note, &inside, "");
        let titled = {
            let mut q = Page::new("q");
            q.objects = p.objects.iter().filter(|o| !matches!(o.kind, Kind::Connector(_))).cloned().collect();
            analyze(&q).0
        };
        assert_eq!(titled.subs[0].title, "Linked note", "without the arrow it is the title");
        let (flow, _, _) = analyze(&p);
        assert_eq!(flow.subs[0].title, "", "{flow:?}");
        assert!(flow.nodes.iter().any(|n| n.label == "Linked note") && flow.links.len() == 1, "{flow:?}");
    }
    mod properties {
        use super::*;
        use proptest::prelude::*;

        fn label() -> impl Strategy<Value = String> {
            proptest::collection::vec(
                prop_oneof![
                    Just("\"".to_owned()),
                    Just("[".to_owned()),
                    Just("]".to_owned()),
                    Just("(".to_owned()),
                    Just(")".to_owned()),
                    Just("{".to_owned()),
                    Just("}".to_owned()),
                    Just("|".to_owned()),
                    Just(";".to_owned()),
                    Just("#".to_owned()),
                    Just("&".to_owned()),
                    Just("<".to_owned()),
                    Just(">".to_owned()),
                    Just("-->".to_owned()),
                    Just("\n".to_owned()),
                    Just("end".to_owned()),
                    Just("subgraph".to_owned()),
                    Just("é".to_owned()),
                    Just(" ".to_owned()),
                    "[a-z0-9]{1,3}",
                ],
                0..8,
            )
            .prop_map(|parts| parts.concat())
        }

        proptest! {
            #![proptest_config(ProptestConfig::with_cases(200))]

            /// Whatever the texts, the flowchart can be imported again with the same nodes, labels, links and subgraph titles.
            #[test]
            fn any_labels_survive_the_round_trip(labels in proptest::collection::vec(label(), 1..7), edges in proptest::collection::vec((0usize..7, 0usize..7, label()), 0..8), grouped in 0usize..4, title in label()) {
                let mut p = Page::new("p");
                let n = labels.len();
                let mut ids = Vec::new();
                // the first `grouped` shapes sit inside a frame
                let inside = grouped.min(n);
                if inside > 0 {
                    p.objects.push(Object::new_box(BoxGeom::Rect, Frame::new(-40.0, -90.0, 260.0 * inside as f64 + 40.0, 260.0), Style::default(), Label::default()));
                    p.objects.push(Object::new_box(BoxGeom::Text, Frame::new(-28.0, -82.0, 100.0, 24.0), Style::default(), Label::new(&title, 16.0, Align::Left)));
                }
                for (i, l) in labels.iter().enumerate() {
                    let x = if i < inside { 260.0 * i as f64 } else { 260.0 * i as f64 + 400.0 };
                    ids.push(shape(&mut p, BoxGeom::Rect, x, 0.0, 120.0, 60.0, l));
                }
                for (a, b, text) in &edges {
                    link(&mut p, &ids[a % n], &ids[b % n], text);
                }
                let out = export(&p);
                let back = page_of(&out.text);
                let (before, _, _) = analyze(&p);
                let (after, skipped, _) = analyze(&back);
                prop_assert_eq!(skipped.total(), 0);
                let nodes = |f: &Flowchart| f.nodes.iter().map(|n| (n.label.clone(), n.sub.map(|s| f.subs[s].title.clone()))).collect::<Vec<_>>();
                let mut b1 = nodes(&before);
                let mut a1 = nodes(&after);
                b1.sort();
                a1.sort();
                prop_assert_eq!(a1, b1);
                let links = |f: &Flowchart| {
                    let mut v: Vec<String> = f.links.iter().map(|l| {
                        let name = |r: Ref| match r { Ref::Node(i) => f.nodes[i].label.clone(), Ref::Sub(i) => f.subs[i].title.clone() };
                        format!("{:?}>{:?}|{:?}", name(l.from), name(l.to), l.label)
                    }).collect();
                    v.sort();
                    v
                };
                prop_assert_eq!(links(&after), links(&before));
                prop_assert_eq!(after.subs.len(), before.subs.len());
                // and the text is stable
                prop_assert_eq!(export(&back).nodes, out.nodes);
            }
        }
    }
}
