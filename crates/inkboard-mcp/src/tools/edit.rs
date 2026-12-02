//! Tools of the MCP v2 plan (lot 3: reading styles, editing); the module is registered in `tools.rs`.
//!
//! The engine does not enforce object locks: `translate`, `update`, `duplicate` and `remove` act on locked objects, only
//! `align` and `distribute` skip them (and the objects of a locked layer). The tools here keep that behavior and report it.

use super::{Res, find, kind_name, obj, os, page_prop, path_prop, richtext, s, summary, summary_in};
use inkboard_core::editor::{AlignMode, Axis, Order};
use inkboard_core::num;
use inkboard_core::{
    Align, ApproxMeasurer, Arrowhead, AttachSide, Color, Connector, Dash, Document, Editor, FontFamily, HeadExt, Id, Kind, Label, Measurer, Object, Page, Pt,
    Rect, RichText, Route, VAlign,
};
use serde_json::{Value, json};
use std::collections::HashSet;

/// Tools exposed by this module (`delete_object` is an existing tool whose `ids` form is handled here).
pub(super) const NAMES: &[&str] = &["find_objects", "move_objects", "arrange_objects", "manage_pages", "duplicate_objects", "point_to_page"];
/// Those that do not modify the board.
pub(super) const READ_ONLY: &[&str] = &["find_objects"];

/// Most objects one call can target.
const MAX_IDS: usize = 2000;
/// Coordinates and offsets given to the tools stay within this distance of the origin.
const MAX_COORD: f64 = 1_000_000.0;

const DASHES: [(&str, Dash); 3] = [("solid", Dash::Solid), ("dashed", Dash::Dashed), ("dotted", Dash::Dotted)];
const FAMILIES: [(&str, FontFamily); 4] = [("sans", FontFamily::Sans), ("hand", FontFamily::Hand), ("serif", FontFamily::Serif), ("mono", FontFamily::Mono)];
const ALIGNS: [(&str, Align); 3] = [("left", Align::Left), ("center", Align::Center), ("right", Align::Right)];
const VALIGNS: [(&str, VAlign); 3] = [("top", VAlign::Top), ("middle", VAlign::Middle), ("bottom", VAlign::Bottom)];
const ROUTES: [(&str, Route); 3] = [("straight", Route::Straight), ("elbow", Route::Elbow), ("curve", Route::Curve)];
const ARROWS: [(&str, (Arrowhead, Arrowhead)); 4] = [
    ("end", (Arrowhead::None, Arrowhead::Arrow)),
    ("start", (Arrowhead::Arrow, Arrowhead::None)),
    ("both", (Arrowhead::Arrow, Arrowhead::Arrow)),
    ("none", (Arrowhead::None, Arrowhead::None)),
];
/// What `head_start` / `head_end` can name: an original arrowhead or an extended one.
#[derive(Clone, Copy)]
pub(super) enum HeadKind {
    Original(Arrowhead),
    Ext(HeadExt),
}

impl HeadKind {
    /// Gives this head to the start (`at_end` false) or the end of the connector.
    pub(super) fn apply(self, c: &mut inkboard_core::Connector, at_end: bool) {
        match (self, at_end) {
            (HeadKind::Original(h), true) => c.set_head_end(h),
            (HeadKind::Original(h), false) => c.set_head_start(h),
            (HeadKind::Ext(e), true) => c.set_ext_end(e),
            (HeadKind::Ext(e), false) => c.set_ext_start(e),
        }
    }
}

/// Names of the arrowheads: the original ones, then the extended ones.
pub(super) fn head_names() -> Vec<&'static str> {
    ["none", "arrow", "triangle", "dot", "bar"].into_iter().chain(HeadExt::ALL.iter().map(|h| h.name())).collect()
}

fn head_kind(name: &str) -> Option<HeadKind> {
    Some(match name {
        "none" => HeadKind::Original(Arrowhead::None),
        "arrow" => HeadKind::Original(Arrowhead::Arrow),
        "triangle" => HeadKind::Original(Arrowhead::Triangle),
        "dot" => HeadKind::Original(Arrowhead::Dot),
        "bar" => HeadKind::Original(Arrowhead::Bar),
        other => HeadKind::Ext(HeadExt::from_name(other)?),
    })
}

/// A head named by `head_start` / `head_end` (`None` when absent).
pub(super) fn head_arg(a: &Value, k: &str) -> Res<Option<HeadKind>> {
    let Some(v) = a.get(k).filter(|v| !v.is_null()) else { return Ok(None) };
    let name = v.as_str().ok_or_else(|| format!("\"{k}\" must be a string (one of: {})", head_names().join(", ")))?;
    head_kind(name).map(Some).ok_or_else(|| format!("unknown {k} \"{name}\" (one of: {})", head_names().join(", ")))
}

const TYPES: [&str; 11] = ["rect", "ellipse", "diamond", "triangle", "sticky", "text", "connector", "table", "image", "formula", "pen"];
const ACTIONS: [&str; 17] = [
    "align_left",
    "align_center_x",
    "align_right",
    "align_top",
    "align_center_y",
    "align_bottom",
    "distribute_horizontal",
    "distribute_vertical",
    "grid",
    "bring_to_front",
    "bring_forward",
    "send_backward",
    "send_to_back",
    "group",
    "ungroup",
    "lock",
    "unlock",
];

fn name_of<T: PartialEq + Copy>(table: &[(&'static str, T)], v: T) -> Option<&'static str> {
    table.iter().find(|t| t.1 == v).map(|t| t.0)
}

fn names<T>(table: &[(&str, T)]) -> String {
    table.iter().map(|t| t.0).collect::<Vec<_>>().join(", ")
}

/* ------------------------------------------------------------ arguments */

/// Optional string parameter; a value of another type is an error (unlike `os`, which ignores it).
fn opt_str<'a>(a: &'a Value, k: &str) -> Res<Option<&'a str>> {
    match a.get(k) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(t)) => Ok(Some(t)),
        Some(_) => Err(format!("\"{k}\" must be a string")),
    }
}

pub(super) fn bool_arg(a: &Value, k: &str) -> Res<Option<bool>> {
    match a.get(k) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Bool(b)) => Ok(Some(*b)),
        Some(_) => Err(format!("\"{k}\" must be true or false")),
    }
}

pub(super) fn num_arg(a: &Value, k: &str, min: f64, max: f64) -> Res<Option<f64>> {
    match a.get(k) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => {
            let n = v.as_f64().ok_or_else(|| format!("\"{k}\" must be a number between {min} and {max}"))?;
            if (min..=max).contains(&n) { Ok(Some(n)) } else { Err(format!("\"{k}\" is out of range: {n} (allowed: {min} to {max})")) }
        }
    }
}

/// Largest `label_offset` the tools accept (units).
const LABEL_OFFSET_MAX: f64 = Connector::LABEL_OFFSET_MAX;

/// What a side parameter asks for: a side, or `auto` (back to the automatic side).
#[derive(Clone, Copy)]
pub(super) enum SideArg {
    Auto,
    Side(AttachSide),
}

impl SideArg {
    pub(super) fn side(self) -> Option<AttachSide> {
        match self {
            SideArg::Auto => None,
            SideArg::Side(s) => Some(s),
        }
    }
}

/// A side parameter (`from_side`, `to_side`); `None` when absent.
pub(super) fn side_arg(a: &Value, k: &str) -> Res<Option<SideArg>> {
    let Some(name) = opt_str(a, k)? else { return Ok(None) };
    if name == "auto" {
        return Ok(Some(SideArg::Auto));
    }
    AttachSide::from_name(name).map(|s| Some(SideArg::Side(s))).ok_or_else(|| format!("unknown {k} \"{name}\" (one of: top, bottom, left, right, auto)"))
}

/// The `label_pos` parameter: where the label of a connector sits along its path (0 start, 1 end).
pub(super) fn label_pos_arg(a: &Value) -> Res<Option<f64>> {
    num_arg(a, "label_pos", 0.0, 1.0)
}

/// The `label_offset` parameter: distance (units) between the path and the label of a connector.
pub(super) fn label_offset_arg(a: &Value) -> Res<Option<f64>> {
    num_arg(a, "label_offset", -LABEL_OFFSET_MAX, LABEL_OFFSET_MAX)
}

/// The `align` parameter: horizontal alignment of the text of a shape.
pub(super) fn align_arg(a: &Value) -> Res<Option<Align>> {
    enum_arg(a, "align", &ALIGNS)
}

/// The `valign` parameter: vertical placement of the text in a shape.
pub(super) fn valign_arg(a: &Value) -> Res<Option<VAlign>> {
    enum_arg(a, "valign", &VALIGNS)
}

/// The `head_scale` parameter: the size factor of the arrowheads, within the range the connector accepts.
pub(super) fn head_scale_arg(a: &Value) -> Res<Option<f32>> {
    let range = Connector::HEAD_SCALE_RANGE;
    Ok(num_arg(a, "head_scale", f64::from(*range.start()), f64::from(*range.end()))?.map(num::f32))
}

fn enum_arg<T: Copy>(a: &Value, k: &str, table: &[(&str, T)]) -> Res<Option<T>> {
    let Some(v) = a.get(k).filter(|v| !v.is_null()) else { return Ok(None) };
    let name = v.as_str().ok_or_else(|| format!("\"{k}\" must be a string (one of: {})", names(table)))?;
    table.iter().find(|t| t.0 == name).map(|t| Some(t.1)).ok_or_else(|| format!("unknown {k} \"{name}\" (one of: {})", names(table)))
}

/// The `dash` parameter (`solid`, `dashed`, `dotted`), shared by `update_object` and `add_connector`.
pub(super) fn dash_arg(a: &Value) -> Res<Option<Dash>> {
    enum_arg(a, "dash", &DASHES)
}

/// Integer in `min..=max` (`default` when absent).
pub(super) fn int_arg(a: &Value, k: &str, min: u64, max: u64, default: u64) -> Res<u64> {
    match a.get(k) {
        None | Some(Value::Null) => Ok(default),
        Some(v) => match v.as_u64() {
            Some(n) if (min..=max).contains(&n) => Ok(n),
            _ => Err(format!("\"{k}\" must be an integer between {min} and {max} (got {v})")),
        },
    }
}

/// List of existing object ids of the current page (1 to `MAX_IDS`, duplicates dropped, order kept).
pub(super) fn ids_arg(ed: &Editor, a: &Value, k: &str) -> Res<Vec<Id>> {
    let list = a.get(k).and_then(Value::as_array).ok_or_else(|| format!("missing \"{k}\" parameter (a list of 1 to {MAX_IDS} object ids)"))?;
    if list.is_empty() || list.len() > MAX_IDS {
        return Err(format!("\"{k}\" must contain 1 to {MAX_IDS} ids (got {})", list.len()));
    }
    let known: HashSet<&str> = ed.page().objects.iter().map(|o| o.id.0.as_str()).collect();
    let (mut ids, mut seen, mut unknown) = (Vec::new(), HashSet::new(), Vec::new());
    for v in list {
        let id = v.as_str().ok_or_else(|| format!("\"{k}\" must contain only id strings"))?;
        if !known.contains(id) {
            unknown.push(id);
        } else if seen.insert(id) {
            ids.push(Id(id.to_owned()));
        }
    }
    if !unknown.is_empty() {
        let more = unknown.len().saturating_sub(10);
        let shown = unknown.into_iter().take(10).collect::<Vec<_>>().join(", ");
        return Err(format!("object(s) not found on this page: {shown}{}", if more > 0 { format!(" … and {more} more") } else { String::new() }));
    }
    Ok(ids)
}

fn r3(x: f64) -> f64 {
    (x * 1000.0).round() / 1000.0
}

fn degrees(rad: f64) -> f64 {
    (rad.to_degrees() * 100.0).round() / 100.0
}

/// Box used to move objects by `x`/`y`: the frame for shapes, images and tables (same as `update_object`), the drawn bounds otherwise.
fn frame_box(page: &Page, o: &Object) -> Rect {
    o.frame().map_or_else(|| page.bounds(o), |f| f.aabb())
}

/* --------------------------------------------------------------- reading */

/// `describe_board` object with `detail: "full"`: the brief summary plus style, font, stacking order, group, lock, rotation, arrow.
pub(super) fn full(doc: &Document, z: usize, o: &Object) -> Value {
    let mut v = summary_in(doc, o);
    let map = v.as_object_mut().expect("object");
    let st = &o.style;
    map.insert(
        "style".into(),
        json!({"stroke": st.stroke.to_hex(), "fill": st.fill.map(Color::to_hex), "width": st.width, "dash": name_of(&DASHES, st.dash),
            "opacity": r3(f64::from(st.opacity)), "roundness": r3(f64::from(st.roundness))}),
    );
    if st.shadow {
        map.get_mut("style").and_then(Value::as_object_mut).expect("style").insert("shadow".into(), json!(true));
    }
    let font = |l: &Label| json!({"family": name_of(&FAMILIES, l.family), "size": l.size, "align": name_of(&ALIGNS, l.align)});
    // the text of a shape also says where it sits vertically, when that is not the middle
    let box_font = |l: &Label| {
        let mut f = font(l);
        if l.valign != VAlign::Middle {
            f["valign"] = json!(name_of(&VALIGNS, l.valign));
        }
        f
    };
    match &o.kind {
        Kind::Box(b) => {
            map.insert("font".into(), box_font(&b.label));
            if b.frame.angle != 0.0 {
                map.insert("rotation".into(), json!(degrees(b.frame.angle)));
            }
        }
        Kind::Image(i) if i.frame.angle != 0.0 => {
            map.insert("rotation".into(), json!(degrees(i.frame.angle)));
        }
        Kind::Table(t) => {
            map.insert("font".into(), json!({"family": name_of(&FAMILIES, t.family), "size": t.size}));
            let rows: Vec<Vec<String>> = t.cells.chunks(t.cols().max(1)).map(|r| r.iter().map(RichText::to_plain).collect()).collect();
            map.insert("cells".into(), json!(rows));
        }
        Kind::Connector(c) => {
            if let Some(l) = &c.label {
                map.insert("font".into(), font(l));
            }
            map.insert("route".into(), json!(name_of(&ROUTES, c.route)));
            for (key, side) in [("from_side", c.start.side()), ("to_side", c.end.side())] {
                if let Some(side) = side {
                    map.insert(key.into(), json!(side.name()));
                }
            }
            if let Some(p) = c.label_pos {
                map.insert("label_pos".into(), json!(r3(p)));
            }
            if c.label_offset != 0.0 {
                map.insert("label_offset".into(), json!(r3(c.label_offset)));
            }
            let arrow = match (c.has_head_start(), c.has_head_end()) {
                (false, true) => "end",
                (true, false) => "start",
                (true, true) => "both",
                (false, false) => "none",
            };
            map.insert("arrow".into(), json!(arrow));
            let head = |h: Arrowhead, ext: Option<HeadExt>| ext.map_or_else(|| format!("{h:?}").to_lowercase(), |e| e.name().to_owned());
            let plain = |h: Arrowhead, ext: Option<HeadExt>| ext.is_none() && [Arrowhead::None, Arrowhead::Arrow].contains(&h);
            if !plain(c.head_start, c.head_start_ext) || !plain(c.head_end, c.head_end_ext) {
                map.insert("heads".into(), json!({"start": head(c.head_start, c.head_start_ext), "end": head(c.head_end, c.head_end_ext)}));
            }
            if c.has_custom_head_scale() {
                map.insert("head_scale".into(), json!(r3(f64::from(c.head_scale))));
            }
            map.insert("stroke".into(), json!(st.stroke.to_hex()));
        }
        _ => {}
    }
    map.insert("z".into(), json!(z));
    if let Some(g) = &o.group {
        map.insert("group".into(), json!(g.0));
    }
    if o.locked {
        map.insert("locked".into(), json!(true));
    }
    v
}

/// Text an object can be searched by: shape text, connector label, table cells (one per line), formula source.
fn searchable(o: &Object) -> String {
    match &o.kind {
        Kind::Box(b) => b.label.text.to_plain(),
        Kind::Connector(c) => c.label.as_ref().map_or_default(|l| l.text.to_plain()),
        Kind::Table(t) => t.cells.iter().map(RichText::to_plain).collect::<Vec<_>>().join("\n"),
        Kind::Image(i) => i.latex.clone().unwrap_or_default(),
        Kind::Pen(_) => String::new(),
    }
}

fn find_objects(ed: &mut Editor, args: &Value) -> Res<Value> {
    let text = opt_str(args, "text")?;
    let pattern = opt_str(args, "regex")?;
    if text.is_some() && pattern.is_some() {
        return Err("give either \"text\" or \"regex\", not both".into());
    }
    if text == Some("") {
        return Err("\"text\" must not be empty".into());
    }
    let re = match pattern {
        None => None,
        Some(p) if p.is_empty() || p.len() > 500 => return Err("\"regex\" must be 1 to 500 characters".into()),
        Some(p) => Some(regex::RegexBuilder::new(p).size_limit(1 << 20).dfa_size_limit(1 << 22).build().map_err(|e| format!("invalid regex: {e}"))?),
    };
    let kind = opt_str(args, "type")?;
    if let Some(k) = kind
        && !TYPES.contains(&k)
    {
        return Err(format!("unknown type \"{k}\" (one of: {})", TYPES.join(", ")));
    }
    let region = match args.get("in_region").filter(|v| !v.is_null()) {
        None => None,
        Some(spec) => {
            let field = |k: &str| spec.get(k).and_then(Value::as_f64);
            match (field("x"), field("y"), field("w"), field("h")) {
                (Some(x), Some(y), Some(w), Some(h)) if w >= 0.0 && h >= 0.0 => Some(Rect::new(x, y, w, h)),
                _ => return Err("\"in_region\" must be {\"x\", \"y\", \"w\", \"h\"}: four numbers, w and h not negative".into()),
            }
        }
    };
    let limit = usize::try_from(int_arg(args, "limit", 1, 500, 50)?).map_err(|e| e.to_string())?;
    let needle = text.map(str::to_lowercase);
    let page = ed.page();
    let (mut count, mut found) = (0usize, Vec::new());
    for o in &page.objects {
        if kind.is_some_and(|k| k != kind_name(o)) || region.is_some_and(|r| !r.intersects(&page.bounds(o))) {
            continue;
        }
        if needle.is_some() || re.is_some() {
            let hay = searchable(o);
            let hit = needle.as_ref().is_some_and(|n| hay.to_lowercase().contains(n)) || re.as_ref().is_some_and(|r| r.is_match(&hay));
            if !hit {
                continue;
            }
        }
        count += 1;
        if found.len() < limit {
            found.push(summary(o));
        }
    }
    Ok(json!({"count": count, "truncated": count > found.len(), "objects": found}))
}

/* --------------------------------------------------------- update_object */

/// Most color replacements one image can carry (same bound as the session's `max_recolor_pairs`).
const MAX_RECOLOR: usize = 256;

/// The `recolor` parameter: an object `{"#origin": "#new"}` or an array of `["#origin", "#new"]` pairs; an empty one clears it.
fn recolor_arg(a: &Value) -> Res<Option<Vec<(Color, Color)>>> {
    let Some(v) = a.get("recolor").filter(|v| !v.is_null()) else { return Ok(None) };
    let shape = "\"recolor\" must be an object {\"#origin\": \"#new\"} or an array of [\"#origin\", \"#new\"] pairs";
    let pairs: Vec<(&str, &str)> = match v {
        Value::Object(m) => m.iter().map(|(k, t)| t.as_str().map(|t| (k.as_str(), t)).ok_or(shape)).collect::<Result<_, _>>()?,
        Value::Array(l) => l
            .iter()
            .map(|p| p.as_array().filter(|p| p.len() == 2).and_then(|p| Some((p[0].as_str()?, p[1].as_str()?))).ok_or(shape))
            .collect::<Result<_, _>>()?,
        _ => return Err(shape.into()),
    };
    if pairs.len() > MAX_RECOLOR {
        return Err(format!("\"recolor\" has {} pairs (maximum {MAX_RECOLOR})", pairs.len()));
    }
    let mut out: Vec<(Color, Color)> = Vec::with_capacity(pairs.len());
    for (from, to) in pairs {
        let parse = |c: &str| Color::parse(c).ok_or_else(|| format!("invalid color \"{c}\" in \"recolor\" (expected #rrggbb or ink)"));
        let (from, to) = (parse(from)?, parse(to)?);
        if from == Color::Ink {
            return Err("\"recolor\": an original color must be a #rrggbb color of the image, not ink".into());
        }
        if out.iter().any(|(f, _)| *f == from) {
            return Err(format!("\"recolor\": original color {} given twice", from.to_hex()));
        }
        if from != to {
            out.push((from, to));
        }
    }
    Ok(Some(out))
}

/// Cell of a table to rewrite.
struct Cell {
    row: usize,
    col: usize,
    text: RichText,
}

/// Parameters of `update_object` added by lot 3, all validated by [`Patch::parse`] before anything is applied.
pub(super) struct Patch {
    width: Option<f64>,
    dash: Option<Dash>,
    opacity: Option<f32>,
    roundness: Option<f32>,
    shadow: Option<bool>,
    size: Option<f64>,
    family: Option<FontFamily>,
    align: Option<Align>,
    valign: Option<VAlign>,
    locked: Option<bool>,
    /// Radians.
    angle: Option<f64>,
    route: Option<Route>,
    arrow: Option<(Arrowhead, Arrowhead)>,
    head_start: Option<HeadKind>,
    head_end: Option<HeadKind>,
    head_scale: Option<f32>,
    from_side: Option<SideArg>,
    to_side: Option<SideArg>,
    label_pos: Option<f64>,
    label_offset: Option<f64>,
    from: Option<Id>,
    to: Option<Id>,
    cell: Option<Cell>,
    /// Image only: the whole new list of color replacements; the flag tells whether the image is an SVG that can be recolored.
    recolor: Option<(Vec<(Color, Color)>, bool)>,
    /// Markdown warnings of the cell text.
    pub(super) warnings: Vec<String>,
}

impl Patch {
    pub(super) fn parse(ed: &Editor, a: &Value, o: &Object) -> Res<Patch> {
        let attachable = |k: &str| -> Res<Option<Id>> {
            let Some(id) = opt_str(a, k)? else { return Ok(None) };
            let t = find(ed, id)?;
            if t.is_attachable() { Ok(Some(t.id.clone())) } else { Err(format!("object {id} cannot be connected (shapes, tables and images only)")) }
        };
        let mut p = Patch {
            width: num_arg(a, "stroke_width", 0.0, 100.0)?,
            dash: enum_arg(a, "dash", &DASHES)?,
            opacity: num_arg(a, "opacity", 0.0, 1.0)?.map(num::f32),
            roundness: num_arg(a, "roundness", 0.0, 1.0)?.map(num::f32),
            shadow: bool_arg(a, "shadow")?,
            size: num_arg(a, "font_size", 4.0, 400.0)?,
            family: enum_arg(a, "font_family", &FAMILIES)?,
            align: enum_arg(a, "align", &ALIGNS)?,
            valign: valign_arg(a)?,
            locked: bool_arg(a, "locked")?,
            angle: num_arg(a, "rotation", -360.0, 360.0)?.map(f64::to_radians),
            route: enum_arg(a, "route", &ROUTES)?,
            arrow: enum_arg(a, "arrow", &ARROWS)?,
            head_start: head_arg(a, "head_start")?,
            head_end: head_arg(a, "head_end")?,
            head_scale: head_scale_arg(a)?,
            from_side: side_arg(a, "from_side")?,
            to_side: side_arg(a, "to_side")?,
            label_pos: label_pos_arg(a)?,
            label_offset: label_offset_arg(a)?,
            from: attachable("from")?,
            to: attachable("to")?,
            cell: None,
            recolor: recolor_arg(a)?.map(|list| {
                let svg = matches!(&o.kind, Kind::Image(i) if !i.is_tinted() && ed.doc.assets.get(&i.asset).is_some_and(|x| x.mime == "image/svg+xml"));
                (list, svg)
            }),
            warnings: Vec::new(),
        };
        if let Some(v) = a.get("cell").filter(|v| !v.is_null()) {
            let Kind::Table(t) = &o.kind else { return Err(format!("\"cell\" only applies to a table (this object is a {})", kind_name(o))) };
            let rc = v.as_array().filter(|l| l.len() == 2).and_then(|l| Some((l[0].as_u64()?, l[1].as_u64()?)));
            let Some((row, col)) = rc else { return Err("\"cell\" must be [row, column]: two integers from 0".into()) };
            let (row, col) = (usize::try_from(row).unwrap_or(usize::MAX), usize::try_from(col).unwrap_or(usize::MAX));
            if row >= t.rows() || col >= t.cols() {
                return Err(format!("cell [{row}, {col}] is outside the table ({} rows, {} columns; indices start at 0)", t.rows(), t.cols()));
            }
            let text = os(a, "text").ok_or("\"cell\" needs the new cell \"text\"")?;
            let mut cell_warnings = Vec::new();
            let rt = richtext::rich(text, richtext::markdown_flag(a)?, &mut cell_warnings);
            p.warnings = cell_warnings.into_iter().map(|w| format!("cell [{row}, {col}]: {w}")).collect();
            p.cell = Some(Cell { row, col, text: rt });
        }
        Ok(p)
    }

    /// True when `text` is the text of a table cell rather than of the object.
    pub(super) fn has_cell(&self) -> bool {
        self.cell.is_some()
    }

    fn has_font(&self) -> bool {
        self.size.is_some() || self.family.is_some() || self.align.is_some()
    }

    fn font(&self, l: &mut Label) {
        if let Some(s) = self.size {
            l.size = s;
        }
        if let Some(f) = self.family {
            l.family = f;
        }
        if let Some(a) = self.align {
            l.align = a;
        }
    }

    /// Applies the validated changes; parameters that make no sense for this kind of object are listed in `warn`.
    /// The arrowheads asked for: `arrow` for both ends, then the head named for an end, which wins for that end.
    fn apply_heads(&self, c: &mut inkboard_core::Connector) {
        if let Some((start, end)) = self.arrow {
            c.set_head_start(start);
            c.set_head_end(end);
        }
        if let Some(h) = self.head_start {
            h.apply(c, false);
        }
        if let Some(h) = self.head_end {
            h.apply(c, true);
        }
    }

    fn apply_style(&self, s: &mut inkboard_core::Style) {
        if let Some(w) = self.width {
            s.width = w;
        }
        if let Some(d) = self.dash {
            s.dash = d;
        }
        if let Some(v) = self.opacity {
            s.opacity = v;
        }
        if let Some(v) = self.roundness {
            s.roundness = v;
        }
        if let Some(v) = self.shadow {
            s.shadow = v;
        }
    }

    /// The changes of a connector: route, heads, ends, sides, label position and font.
    fn apply_connector(&self, c: &mut Connector, warn: &mut Vec<String>) {
        if let Some(r) = self.route {
            c.route = r;
        }
        self.apply_heads(c);
        if let Some(v) = self.head_scale {
            c.set_head_scale(v);
        }
        if let Some(id) = &self.from {
            c.start = inkboard_core::End::bound(id.clone());
        }
        if let Some(id) = &self.to {
            c.end = inkboard_core::End::bound(id.clone());
        }
        for (name, side, end) in [("from_side", self.from_side, &mut c.start), ("to_side", self.to_side, &mut c.end)] {
            let Some(side) = side.map(SideArg::side) else { continue };
            if matches!(end, inkboard_core::End::Free { .. }) && side.is_some() {
                warn.push(format!("{name} ignored: this end of the connector is not attached to an object"));
            } else {
                end.set_side(side);
            }
        }
        if self.label_pos.is_some() || self.label_offset.is_some() {
            if c.label.is_some() {
                if let Some(p) = self.label_pos {
                    c.set_label_pos(Some(p));
                }
                if let Some(d) = self.label_offset {
                    c.set_label_offset(d);
                }
            } else {
                warn.push("label_pos and label_offset place the label, and this connector has no label (give `text` too)".into());
            }
        }
        match &mut c.label {
            Some(l) => self.font(l),
            None if self.has_font() => {
                warn.push("font_size, font_family and align apply to the label, and this connector has no label (give `text` too)".into());
            }
            None => {}
        }
    }

    pub(super) fn apply(&self, o: &mut Object, warn: &mut Vec<String>) {
        self.apply_style(&mut o.style);
        if let Some(l) = self.locked {
            o.locked = l;
        }
        let kind = kind_name(o);
        let present = |ps: &[(&'static str, bool)]| ps.iter().filter(|p| p.1).map(|p| p.0).collect::<Vec<_>>();
        let font =
            [("font_size", self.size.is_some()), ("font_family", self.family.is_some()), ("align", self.align.is_some()), ("valign", self.valign.is_some())];
        let link = [
            ("route", self.route.is_some()),
            ("arrow", self.arrow.is_some()),
            ("head_start", self.head_start.is_some()),
            ("head_end", self.head_end.is_some()),
            ("head_scale", self.head_scale.is_some()),
            ("from_side", self.from_side.is_some()),
            ("to_side", self.to_side.is_some()),
            ("label_pos", self.label_pos.is_some()),
            ("label_offset", self.label_offset.is_some()),
            ("from", self.from.is_some()),
            ("to", self.to.is_some()),
        ];
        let rotation = [("rotation", self.angle.is_some())];
        let recolor = [("recolor", self.recolor.is_some() && !matches!(o.kind, Kind::Image(_)))];
        let mut ignored: Vec<&str> = Vec::new();
        match &mut o.kind {
            Kind::Box(b) => {
                if let Some(r) = self.angle {
                    b.frame.angle = r;
                }
                if self.has_font() {
                    self.font(&mut b.label);
                    b.fit(&ApproxMeasurer);
                }
                if let Some(v) = self.valign {
                    b.label.valign = v;
                }
                ignored.extend(present(&link));
            }
            Kind::Image(i) => {
                if let Some(r) = self.angle {
                    i.frame.angle = r;
                }
                match &self.recolor {
                    Some((list, true)) => i.recolor.clone_from(list),
                    Some((_, false)) => warn.push("recolor only applies to an imported SVG image that is not a formula or a monochrome icon (ignored)".into()),
                    None => {}
                }
                ignored.extend(present(&font));
                ignored.extend(present(&link));
            }
            Kind::Table(t) => {
                if let Some(s) = self.size {
                    t.size = s;
                }
                if let Some(f) = self.family {
                    t.family = f;
                }
                if let Some(c) = &self.cell {
                    if let Some(slot) = t.cell_mut(c.row, c.col) {
                        *slot = c.text.clone();
                    }
                    // as `add_table`: the column is at least as wide as its widest text
                    let widest = ApproxMeasurer.width(&c.text.to_plain(), FontFamily::Sans, 18.0, true);
                    t.col_w[c.col] = t.col_w[c.col].max((widest + 28.0).ceil());
                }
                ignored.extend(present(&[("align", self.align.is_some()), ("valign", self.valign.is_some())]));
                ignored.extend(present(&rotation));
                ignored.extend(present(&link));
            }
            Kind::Connector(c) => {
                self.apply_connector(c, warn);
                ignored.extend(present(&[("valign", self.valign.is_some())]));
                ignored.extend(present(&rotation));
            }
            Kind::Pen(_) => {
                ignored.extend(present(&font));
                ignored.extend(present(&rotation));
                ignored.extend(present(&link));
            }
        }
        ignored.extend(present(&recolor));
        if !ignored.is_empty() {
            warn.push(format!("{} not applicable to a {kind} (ignored)", ignored.join(", ")));
        }
    }
}

/* ------------------------------------------------------------ edit tools */

fn delete_objects(ed: &mut Editor, a: &Value) -> Res<Value> {
    let has = |k: &str| a.get(k).is_some_and(|v| !v.is_null());
    match (has("id"), has("ids")) {
        (true, true) => Err("give either \"id\" or \"ids\", not both".into()),
        (false, false) => Err("missing \"id\" (one object) or \"ids\" (a list of objects) parameter".into()),
        (true, false) => {
            let id = find(ed, s(a, "id")?)?.id.clone();
            ed.remove(std::slice::from_ref(&id));
            Ok(json!({"deleted": id.0}))
        }
        (false, true) => {
            let ids = ids_arg(ed, a, "ids")?;
            ed.remove(&ids);
            Ok(json!({"deleted": ids.iter().map(|i| i.0.clone()).collect::<Vec<_>>()}))
        }
    }
}

fn move_objects(ed: &mut Editor, a: &Value) -> Res<Value> {
    let mut ids = ids_arg(ed, a, "ids")?;
    // by default a group moves as a whole (an icon and its label); `group: false` moves only the listed objects
    let listed = ids.len();
    if bool_arg(a, "group")?.unwrap_or(true) {
        let page = ed.page();
        let groups: HashSet<_> = ids.iter().filter_map(|i| page.get(i)).filter_map(|o| o.group.clone()).collect();
        let known: HashSet<Id> = ids.iter().cloned().collect();
        let members: Vec<Id> =
            page.objects.iter().filter(|o| o.group.as_ref().is_some_and(|g| groups.contains(g)) && !known.contains(&o.id)).map(|o| o.id.clone()).collect();
        ids.extend(members);
    }
    let [dx, dy, x, y] = ["dx", "dy", "x", "y"].map(|k| num_arg(a, k, -MAX_COORD, MAX_COORD));
    let (dx, dy, x, y) = (dx?, dy?, x?, y?);
    let d = match (dx.is_some() || dy.is_some(), x.is_some() || y.is_some()) {
        (true, true) => return Err("give either dx/dy (relative move) or x/y (new top-left corner), not both".into()),
        (false, false) => return Err("give dx/dy (relative move) or x/y (new top-left corner of the bounding box of the objects)".into()),
        (true, false) => Pt::new(dx.unwrap_or(0.0), dy.unwrap_or(0.0)),
        (false, true) => {
            let page = ed.page();
            let b = ids.iter().filter_map(|i| page.get(i)).map(|o| frame_box(page, o)).reduce(|p, q| p.union(&q)).ok_or("no object to move")?;
            Pt::new(x.map_or(0.0, |x| x - b.x), y.map_or(0.0, |y| y - b.y))
        }
    };
    ed.translate(&ids, d);
    let mut out = json!({"moved": ids.len(), "dx": r3(d.x), "dy": r3(d.y)});
    if ids.len() > listed {
        out["group_members_added"] = json!(ids.len() - listed);
    }
    Ok(out)
}

fn arrange_objects(ed: &mut Editor, a: &Value) -> Res<Value> {
    let action = s(a, "action")?;
    if !ACTIONS.contains(&action) {
        return Err(format!("unknown action \"{action}\" (one of: {})", ACTIONS.join(", ")));
    }
    let ids = ids_arg(ed, a, "ids")?;
    let wanted: HashSet<&Id> = ids.iter().collect();
    let page = ed.page();
    let locked: Vec<String> = page.objects.iter().filter(|o| wanted.contains(&o.id) && page.is_locked(o)).map(|o| o.id.0.clone()).collect();
    let free = ids.len() - locked.len();
    let need = if action.starts_with("distribute") {
        3
    } else if action.starts_with("align") {
        2
    } else {
        0
    };
    if free < need {
        return Err(format!("{action} needs at least {need} unlocked objects (got {free} of {}; locked objects are skipped)", ids.len()));
    }
    if action == "group" && ids.len() < 2 {
        return Err("group needs at least 2 objects".into());
    }
    let grouped = page.objects.iter().filter(|o| wanted.contains(&o.id) && o.group.is_some()).count();
    let mut out = json!({"action": action, "objects": ids.len()});
    match action {
        "align_left" => ed.align(&ids, AlignMode::Left),
        "align_center_x" => ed.align(&ids, AlignMode::CenterX),
        "align_right" => ed.align(&ids, AlignMode::Right),
        "align_top" => ed.align(&ids, AlignMode::Top),
        "align_center_y" => ed.align(&ids, AlignMode::CenterY),
        "align_bottom" => ed.align(&ids, AlignMode::Bottom),
        "distribute_horizontal" => ed.distribute(&ids, Axis::Horizontal),
        "distribute_vertical" => ed.distribute(&ids, Axis::Vertical),
        "grid" => grid(ed, a, &ids, &mut out)?,
        "bring_to_front" => ed.reorder(&ids, Order::Front),
        "bring_forward" => ed.reorder(&ids, Order::Forward),
        "send_backward" => ed.reorder(&ids, Order::Backward),
        "send_to_back" => ed.reorder(&ids, Order::Back),
        "group" => {
            ed.group(&ids);
            out["group"] = json!(ed.page().get(&ids[0]).and_then(|o| o.group.as_ref()).map(|g| g.0.clone()));
        }
        "ungroup" => {
            ed.ungroup(&ids);
            out["ungrouped"] = json!(grouped);
        }
        "lock" => ed.set_locked(&ids, true),
        _ => ed.set_locked(&ids, false),
    }
    if (need > 0) && !locked.is_empty() {
        out["skipped_locked"] = json!(locked);
    }
    Ok(out)
}

/// `arrange_objects` with `action: "grid"`: the objects (a group, such as an icon with its label, counts as one) in the order given, row by row.
fn grid(ed: &mut Editor, a: &Value, ids: &[Id], out: &mut Value) -> Res<()> {
    if a.get("columns").is_none_or(Value::is_null) {
        return Err(format!("grid needs \"columns\" (an integer from 1 to {MAX_IDS})"));
    }
    let columns = usize::try_from(int_arg(a, "columns", 1, MAX_IDS as u64, 1)?).map_err(|e| e.to_string())?;
    let (gap_x, gap_y) = (num_arg(a, "gap_x", 0.0, MAX_COORD)?.unwrap_or(80.0), num_arg(a, "gap_y", 0.0, MAX_COORD)?.unwrap_or(80.0));
    let fit = match opt_str(a, "cell")?.unwrap_or("max") {
        "max" => false,
        "fit" => true,
        c => {
            return Err(format!(
                "unknown cell \"{c}\" (max: every cell as large as the largest object, fit: each column and row as large as its largest object)"
            ));
        }
    };
    let start = match opt_str(a, "align")?.unwrap_or("center") {
        "center" => false,
        "start" => true,
        c => return Err(format!("unknown align \"{c}\" for a grid (center, start)")),
    };
    let origin = match a.get("origin").filter(|v| !v.is_null()) {
        None => None,
        Some(o) => {
            let n = |k: &str| o.get(k).and_then(Value::as_f64).filter(|v| v.abs() <= MAX_COORD).ok_or("\"origin\" needs numeric x and y");
            Some(Pt::new(n("x")?, n("y")?))
        }
    };
    // items: a group is one (positioned by the box of all its members), in the order of the first id met; connectors and locked objects are left alone
    let page = ed.page();
    let mut items: Vec<(Vec<Id>, Rect)> = Vec::new();
    let (mut seen, mut skipped_locked, mut skipped_connectors) = (HashSet::new(), Vec::new(), Vec::new());
    for id in ids {
        let Some(o) = page.get(id) else { continue };
        if matches!(o.kind, Kind::Connector(_)) {
            skipped_connectors.push(id.0.clone());
            continue;
        }
        let members = page.expand_groups(std::slice::from_ref(id));
        if !seen.insert(members[0].clone()) {
            continue;
        }
        if members.iter().filter_map(|m| page.get(m)).any(|m| page.is_locked(m)) {
            skipped_locked.push(id.0.clone());
            continue;
        }
        let rect = members.iter().filter_map(|m| page.get(m)).map(|m| frame_box(page, m)).reduce(|p, q| p.union(&q)).ok_or("object without a box")?;
        items.push((members, rect));
    }
    if items.is_empty() {
        return Err("grid needs at least one unlocked object that is not a connector".into());
    }
    let union = items.iter().map(|i| i.1).reduce(|p, q| p.union(&q)).unwrap_or_default();
    let at = origin.unwrap_or(Pt::new(union.x, union.y));
    let rows = items.len().div_ceil(columns);
    let (max_w, max_h) = items.iter().fold((0.0f64, 0.0f64), |m, i| (m.0.max(i.1.w), m.1.max(i.1.h)));
    let col_w: Vec<f64> =
        (0..columns.min(items.len())).map(|c| if fit { items.iter().skip(c).step_by(columns).map(|i| i.1.w).fold(0.0, f64::max) } else { max_w }).collect();
    let row_h: Vec<f64> = (0..rows).map(|r| if fit { items[r * columns..].iter().take(columns).map(|i| i.1.h).fold(0.0, f64::max) } else { max_h }).collect();
    let mut placed = Vec::new();
    ed.transact(|ed| {
        for (k, (members, rect)) in items.iter().enumerate() {
            let (c, r) = (k % columns, k / columns);
            let cell = Pt::new(at.x + col_w[..c].iter().sum::<f64>() + num::f64_of(c) * gap_x, at.y + row_h[..r].iter().sum::<f64>() + num::f64_of(r) * gap_y);
            let target = if start { cell } else { Pt::new(cell.x + (col_w[c] - rect.w) / 2.0, cell.y + (row_h[r] - rect.h) / 2.0) };
            ed.translate(members, Pt::new(target.x - rect.x, target.y - rect.y));
            placed.push(json!({"id": members[0].0, "x": r3(target.x), "y": r3(target.y)}));
        }
    });
    out["columns"] = json!(columns);
    out["rows"] = json!(rows);
    out["placed"] = json!(placed);
    if !skipped_locked.is_empty() {
        out["skipped_locked"] = json!(skipped_locked);
    }
    if !skipped_connectors.is_empty() {
        out["skipped_connectors"] = json!(skipped_connectors);
    }
    Ok(())
}

/// The pages of a board as `{number, name, objects}`; a page that objects lead to (see `point_to_page`) adds `linked_from`:
/// `[{page, id}]`, the page number and the id of each such object.
pub(super) fn pages_listing(doc: &inkboard_core::Document) -> Vec<Value> {
    doc.pages
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let mut v = json!({"number": i + 1, "name": p.name, "objects": p.objects.len()});
            let from: Vec<Value> = doc
                .pages
                .iter()
                .enumerate()
                .flat_map(|(n, q)| q.objects.iter().filter(|o| o.link.as_ref() == Some(&p.id)).map(move |o| json!({"page": n + 1, "id": o.id.0})))
                .collect();
            if !from.is_empty() {
                v["linked_from"] = json!(from);
            }
            v
        })
        .collect()
}

fn manage_pages(ed: &mut Editor, a: &Value) -> Res<Value> {
    let action = s(a, "action")?;
    if !["rename", "delete", "list"].contains(&action) {
        return Err(format!("unknown action \"{action}\" (rename, delete, list)"));
    }
    if action == "list" {
        return Ok(json!({"pages": pages_listing(&ed.doc)}));
    }
    // `apply` already resolved `page` into the current page; refuse to guess which page is meant
    if a.get("page").is_none() {
        return Err(format!("\"page\" is required to {action} a page (number from 1, or name)"));
    }
    let id = ed.current.clone();
    let index = ed.doc.pages.iter().position(|p| p.id == id).ok_or("page not found")?;
    let (number, old, objects) = (index + 1, ed.doc.pages[index].name.clone(), ed.doc.pages[index].objects.len());
    if action == "delete" {
        if ed.doc.pages.len() <= 1 {
            return Err("cannot delete the last page of a board".into());
        }
        ed.remove_page(&id);
        return Ok(json!({"deleted": {"number": number, "name": old}, "objects_removed": objects, "pages": ed.doc.pages.len()}));
    }
    let name = opt_str(a, "name")?.map(str::trim).filter(|n| !n.is_empty()).ok_or("\"name\" is required to rename a page (not empty)")?;
    if name.chars().count() > 120 {
        return Err("\"name\" is too long (120 characters at most)".into());
    }
    ed.rename_page(&id, name);
    let mut out = json!({"page": number, "name": name, "previous_name": old});
    if ed.doc.pages.iter().any(|p| p.id != id && p.name == name) {
        richtext::add_warnings(&mut out, vec![format!("another page is already named \"{name}\": refer to pages by number")]);
    }
    Ok(out)
}

/// The page a tool argument designates (a number from 1, or a name; a number written as text counts as the number).
fn page_named<'a>(ed: &'a Editor, spec: &Value) -> Res<&'a inkboard_core::Page> {
    let pages = &ed.doc.pages;
    let found = match spec {
        Value::Number(n) => n.as_u64().and_then(|n| usize::try_from(n).ok()).and_then(|n| n.checked_sub(1)).and_then(|i| pages.get(i)),
        Value::String(name) => {
            pages.iter().find(|p| &p.name == name).or_else(|| name.trim().parse::<usize>().ok().and_then(|n| n.checked_sub(1)).and_then(|i| pages.get(i)))
        }
        _ => None,
    };
    found.ok_or_else(|| format!("page not found ({spec}); the board has {} page(s)", pages.len()))
}

fn point_to_page(ed: &mut Editor, a: &Value) -> Res<Value> {
    let id = find(ed, s(a, "id")?)?.id.clone();
    let remove = a.get("remove").and_then(Value::as_bool).unwrap_or(false);
    let to = a.get("to").filter(|v| !v.is_null());
    let target = match (to, remove) {
        (Some(_), true) => return Err("give `to` or `remove`, not both".into()),
        (None, false) => return Err("give `to` or `remove`: the target page, or true to remove the link".into()),
        (Some(spec), false) => Some(page_named(ed, spec)?.id.clone()),
        (None, true) => None,
    };
    if target.as_ref() == Some(&ed.current) {
        return Err("an object cannot lead to its own page: pick another page than the object's (same page)".into());
    }
    let page = ed.page();
    if page.get(&id).is_some_and(|o| page.is_locked(o)) {
        return Err("the object is locked: unlock it first (update_object with locked false)".into());
    }
    if !ed.set_link(&id, target.clone()) {
        return Err("the link was refused (the board is read-only)".into());
    }
    let linked = target.and_then(|t| ed.doc.pages.iter().position(|p| p.id == t).map(|i| json!({"number": i + 1, "name": ed.doc.pages[i].name})));
    Ok(json!({"id": id.0, "linked_to": linked.unwrap_or(Value::Null)}))
}

fn duplicate_objects(ed: &mut Editor, a: &Value) -> Res<Value> {
    let ids = ids_arg(ed, a, "ids")?;
    let (dx, dy) = (num_arg(a, "dx", -MAX_COORD, MAX_COORD)?.unwrap_or(40.0), num_arg(a, "dy", -MAX_COORD, MAX_COORD)?.unwrap_or(40.0));
    let count = usize::try_from(int_arg(a, "count", 1, 50, 1)?).map_err(|e| e.to_string())?;
    if ids.len() * count > 10_000 {
        return Err(format!("too many copies ({} objects x {count}; 10000 at most)", ids.len()));
    }
    // copies are made in page order, whatever the order of `ids`
    let sources: Vec<String> = ed.page().objects.iter().filter(|o| ids.contains(&o.id)).map(|o| o.id.0.clone()).collect();
    let created = ed.transact(|e| {
        let mut all = Vec::new();
        for k in 1..=count {
            all.extend(e.duplicate(&ids, Pt::new(dx * num::f64_of(k), dy * num::f64_of(k))));
        }
        all
    });
    Ok(json!({"created": created.len(), "sources": sources, "ids": created.iter().map(|i| i.0.clone()).collect::<Vec<_>>()}))
}

/* ----------------------------------------------------------------- schemas */

/// Schemas for `tools/list`.
pub(super) fn specs() -> Vec<Value> {
    let ids = |what: &str| json!({"type": "array", "items": {"type": "string"}, "minItems": 1, "maxItems": MAX_IDS, "description": format!("Ids of the objects {what} (1 to {MAX_IDS}; ids come from describe_board, find_objects or the add_* tools). {}", if what == "to move" { "The groups of these objects move whole unless `group` is false." } else { "Groups are not expanded: list every member." })});
    vec![
        json!({"name": "find_objects",
            "description": "Finds objects on a page without reading the whole board: by text, regex, type or area. Filters combine (all must match). `text` is a case-insensitive substring of a shape's text, a connector's label, a table's cells or a formula's LaTeX. `in_region` keeps objects whose bounding box overlaps the rectangle. Returns `count` (all matches), `truncated` (more than `limit`) and `objects` (same summaries as describe_board).",
            "inputSchema": obj(json!({"path": path_prop(), "page": page_prop(),
                "text": {"type": "string", "description": "Case-insensitive substring (not empty)."},
                "regex": {"type": "string", "description": "Regular expression (Rust syntax, 500 characters at most, matched anywhere in the text; use (?i) for case-insensitive). Alternative to `text`."},
                "type": {"type": "string", "enum": TYPES},
                "in_region": {"type": "object", "properties": {"x": {"type": "number"}, "y": {"type": "number"}, "w": {"type": "number"}, "h": {"type": "number"}}, "required": ["x", "y", "w", "h"], "description": "Rectangle of the board, same units as x/y/w/h."},
                "limit": {"type": "integer", "minimum": 1, "maximum": 500, "description": "Default 50."}}), &[])}),
        json!({"name": "move_objects",
            "description": "Moves objects together. Either relative (`dx`, `dy`) or absolute (`x`, `y`: new top-left corner of the bounding box of all the objects, as update_object's x/y for one). By default every member of the groups of the given ids moves too (an icon from add_icon moves with its label; `group_members_added` tells how many were added); `group: false` moves only the listed ids. Connectors bound to moved objects follow. Locked objects move too.",
            "inputSchema": obj(json!({"path": path_prop(), "page": page_prop(), "ids": ids("to move"),
                "group": {"type": "boolean", "description": "Default true: also move the other members of the groups of `ids`. false: move only the listed objects."},
                "dx": {"type": "number", "description": "Horizontal offset (right is positive)."}, "dy": {"type": "number", "description": "Vertical offset (down is positive)."},
                "x": {"type": "number", "description": "New left edge of the group of objects."}, "y": {"type": "number", "description": "New top edge of the group of objects."}}), &["ids"])}),
        json!({"name": "arrange_objects",
            "description": "Aligns, distributes, arranges in a grid, stacks, groups or locks objects. align_*: at least 2 unlocked objects, aligned on their common bounding box. distribute_*: at least 3 unlocked objects, equal gaps between the two outermost (an error otherwise; the engine alone would do nothing). Locked objects are skipped by align/distribute and reported in `skipped_locked`. bring_to_front/bring_forward/send_backward/send_to_back change the stacking order (`z` of describe_board detail \"full\"). group (2+ objects, returns `group`), ungroup, lock, unlock. \
            grid: lays the objects out in `columns` columns, in the order of `ids`, row by row (an icon and its label move together and count as one; connectors and locked objects are skipped and reported; bound arrows follow). \
            `gap_x`, `gap_y` (default 80) between cells; `origin` {x, y} is the top-left of the grid (default: top-left of the current box of the objects); `cell` \"max\" (default: every cell as large as the largest object) or \"fit\" (each column as wide and each row as tall as its largest object); `align` \"center\" (default) or \"start\" (top-left) inside the cell. Returns `columns`, `rows` and `placed` (id, x, y of each item).",
            "inputSchema": obj(json!({"path": path_prop(), "page": page_prop(), "ids": ids("to arrange"), "action": {"type": "string", "enum": ACTIONS},
                "columns": {"type": "integer", "minimum": 1, "maximum": MAX_IDS, "description": "grid only (required): number of columns."},
                "gap_x": {"type": "number", "minimum": 0, "description": "grid only: horizontal gap between cells (default 80)."}, "gap_y": {"type": "number", "minimum": 0, "description": "grid only: vertical gap between cells (default 80)."},
                "origin": {"type": "object", "properties": {"x": {"type": "number"}, "y": {"type": "number"}}, "required": ["x", "y"], "description": "grid only: top-left corner of the grid (default: top-left of the objects' current box)."},
                "cell": {"type": "string", "enum": ["max", "fit"], "description": "grid only: max (default) or fit."},
                "align": {"type": "string", "enum": ["center", "start"], "description": "grid only: placement inside the cell (default center)."}}), &["ids", "action"])}),
        json!({"name": "manage_pages",
            "description": "Lists, renames or deletes pages (add_page creates them). `list` returns number, name and object count, and `linked_from` (the page number and id of each object that leads to the page, see point_to_page) for a page that is linked. `rename` and `delete` need `page` (number from 1, or name); rename also needs `name`. The last page of a board cannot be deleted; deleting a page deletes its objects.",
            "inputSchema": obj(json!({"path": path_prop(), "page": page_prop(), "action": {"type": "string", "enum": ["rename", "delete", "list"]},
                "name": {"type": "string", "description": "New name (rename), 120 characters at most."}}), &["action"])}),
        json!({"name": "point_to_page",
            "description": "Makes an object lead to another page of the board, or removes that link. In the application a small arrow on the object opens the page, and with the option *Zoom into links* zooming in on a large linked object shows that page inside it, then opens it without a jump: use it for an overview whose blocks each have their detail page.             `id` is the object (on `page`, default the first); `to` is the target page (number from 1, or name); `remove` true removes the link instead. A link replaces the web address of the object, if it had one. The target must be another page than the object's own; a locked object keeps its state (unlock it first).             Returns `linked_to` {number, name}, or null after a removal. `describe_board` with detail \"full\" gives `link` for a linked object ({page, name}; {page: null, broken: true} if the page was deleted).",
            "inputSchema": obj(json!({"path": path_prop(), "page": page_prop(), "id": {"type": "string", "description": "The object to link."},
                "to": {"type": ["integer", "string"], "description": "Target page: number from 1, or name."},
                "remove": {"type": "boolean", "description": "true: remove the link (not with `to`)."}}), &["id"])}),
        json!({"name": "duplicate_objects",
            "description": "Copies objects, each copy shifted by (dx, dy) from the previous one (default 40, 40; `count` copies, default 1, 50 at most). Connectors between copied objects are copied and linked to the copies; a connector linked to an object that is not copied becomes free in the copy. Groups are copied as new groups. Returns `sources` (copied ids in page order) and `ids` (new ids: copy 1 in the order of `sources`, then copy 2...).",
            "inputSchema": obj(json!({"path": path_prop(), "page": page_prop(), "ids": ids("to copy"),
                "dx": {"type": "number", "description": "Default 40."}, "dy": {"type": "number", "description": "Default 40."},
                "count": {"type": "integer", "minimum": 1, "maximum": 50, "description": "Default 1."}}), &["ids"])}),
    ]
}

/// Runs the tool when this module owns it, `None` otherwise.
pub(super) fn apply(ed: &mut Editor, name: &str, a: &Value) -> Option<Res<Value>> {
    Some(match name {
        "find_objects" => find_objects(ed, a),
        "move_objects" => move_objects(ed, a),
        "arrange_objects" => arrange_objects(ed, a),
        "manage_pages" => manage_pages(ed, a),
        "duplicate_objects" => duplicate_objects(ed, a),
        "point_to_page" => point_to_page(ed, a),
        // intercepts the existing tool to accept `ids` (the historical arm in `tools.rs` is no longer reached)
        "delete_object" => delete_objects(ed, a),
        _ => return None,
    })
}
