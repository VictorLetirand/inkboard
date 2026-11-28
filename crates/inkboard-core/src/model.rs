//! Document model: objects, pages, layers, assets.

use crate::connector::{Arrowhead, Connector, base_head_size};
use crate::geom::{Frame, Pt, Rect};
use crate::style::{Align, Color, FontFamily, Style};
use crate::svgcolor::Rgb;
use crate::text::{Measurer, RichText, TextLayout, layout_rich};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

/* ------------------------------------------------------------------ Id */

/// Opaque id of an object, page, layer or asset.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Id(pub String);

static ID_COUNTER: AtomicU64 = AtomicU64::new(1);
static ID_SEED: AtomicU64 = AtomicU64::new(0);

/// Initializes the id seed (useful on platforms without a clock).
pub fn seed_ids(seed: u64) {
    ID_SEED.store(seed, Ordering::Relaxed);
}

fn next_seed() -> u64 {
    let s = ID_SEED.load(Ordering::Relaxed);
    if s != 0 {
        return s;
    }
    #[cfg(not(target_arch = "wasm32"))]
    let t = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0x9E37_79B9, |d| d.as_secs().wrapping_mul(1_000_000_000).wrapping_add(u64::from(d.subsec_nanos())));
    // no clock on wasm32: the web entry point must call `seed_ids` (with crypto.getRandomValues) before the first id
    #[cfg(target_arch = "wasm32")]
    let t = 0x9E37_79B9_7F4A_7C15u64;
    let t = t | 1;
    ID_SEED.store(t, Ordering::Relaxed);
    t
}

impl Id {
    /// New unique id (base 36, 10 characters).
    pub fn new() -> Id {
        let mut x = next_seed() ^ ID_COUNTER.fetch_add(1, Ordering::Relaxed).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        x ^= x >> 33;
        x = x.wrapping_mul(0xFF51_AFD7_ED55_8CCD);
        x ^= x >> 33;
        x = x.wrapping_mul(0xC4CE_B9FE_1A85_EC53);
        x ^= x >> 33;
        let digits = b"0123456789abcdefghijklmnopqrstuvwxyz";
        let s: String = (0..10)
            .map(|_| {
                let d = digits[(x % 36) as usize] as char;
                x /= 36;
                d
            })
            .collect();
        Id(s)
    }
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}
impl Default for Id {
    fn default() -> Self {
        Id::new()
    }
}
impl From<&str> for Id {
    fn from(s: &str) -> Self {
        Id(s.to_owned())
    }
}
impl fmt::Display for Id {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

pub type AssetId = Id;

/* --------------------------------------------------------------- Texte */

/// Text of an object and its general formatting.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Label {
    #[serde(default)]
    pub text: RichText,
    #[serde(default)]
    pub family: FontFamily,
    pub size: f64,
    #[serde(default)]
    pub align: Align,
    /// Vertical placement of the text block in its area; only written when it is not the usual middle.
    #[serde(default, skip_serializing_if = "VAlign::is_middle")]
    pub valign: VAlign,
}

/// Vertical alignment of a text block inside the text area of its object.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VAlign {
    Top,
    #[default]
    Middle,
    Bottom,
}

impl VAlign {
    #[allow(clippy::trivially_copy_pass_by_ref, reason = "the signature serde asks of `skip_serializing_if`")]
    fn is_middle(&self) -> bool {
        *self == VAlign::Middle
    }
    /// Name used by the MCP server (`top`, `middle`, `bottom`).
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            VAlign::Top => "top",
            VAlign::Middle => "middle",
            VAlign::Bottom => "bottom",
        }
    }
    #[must_use]
    pub fn from_name(name: &str) -> Option<VAlign> {
        [VAlign::Top, VAlign::Middle, VAlign::Bottom].into_iter().find(|v| v.name() == name)
    }
    /// Top of a block of height `block` inside an area of height `area_h` starting at `area_y` (a block taller than the area starts at the top).
    #[must_use]
    pub fn block_top(self, area_y: f64, area_h: f64, block: f64) -> f64 {
        if block > area_h {
            return area_y;
        }
        match self {
            VAlign::Top => area_y,
            VAlign::Middle => area_y + (area_h - block) / 2.0,
            VAlign::Bottom => area_y + area_h - block,
        }
    }
}

impl Default for Label {
    fn default() -> Self {
        Self { text: RichText::default(), family: FontFamily::Sans, size: 20.0, align: Align::Center, valign: VAlign::Middle }
    }
}

impl Label {
    #[must_use]
    pub fn new(text: &str, size: f64, align: Align) -> Self {
        Self { text: RichText::plain(text), family: FontFamily::Sans, size, align, valign: VAlign::Middle }
    }
    #[must_use]
    pub fn line_height(&self) -> f64 {
        self.size * 1.3
    }
}

/* ------------------------------------------------------------- Formes */

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BoxGeom {
    Rect,
    Ellipse,
    Diamond,
    Triangle,
    /// Sticky note (colored background, shadow).
    Sticky,
    /// Free text (no outline or fill, automatic size).
    Text,
}

impl BoxGeom {
    /// "Outline" shape used for attachment points and click tests.
    #[must_use]
    pub fn outline(self) -> Outline {
        match self {
            BoxGeom::Ellipse => Outline::Ellipse,
            BoxGeom::Diamond => Outline::Diamond,
            BoxGeom::Triangle => Outline::Triangle,
            _ => Outline::Rect,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outline {
    Rect,
    Ellipse,
    Diamond,
    Triangle,
}

impl Outline {
    /// Outline polygon in the local frame (origin at the center).
    #[must_use]
    pub fn polygon(self, w: f64, h: f64) -> Vec<Pt> {
        let (hw, hh) = (w / 2.0, h / 2.0);
        match self {
            Outline::Diamond => vec![Pt::new(0.0, -hh), Pt::new(hw, 0.0), Pt::new(0.0, hh), Pt::new(-hw, 0.0)],
            Outline::Triangle => vec![Pt::new(0.0, -hh), Pt::new(hw, hh), Pt::new(-hw, hh)],
            _ => vec![Pt::new(-hw, -hh), Pt::new(hw, -hh), Pt::new(hw, hh), Pt::new(-hw, hh)],
        }
    }
}

/// "Box" object: shape, sticky note or free text.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BoxObj {
    pub geom: BoxGeom,
    pub frame: Frame,
    #[serde(default)]
    pub label: Label,
    /// Programming language when the box is a code block (its text is then colored automatically).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lang: Option<crate::highlight::Lang>,
    /// A rectangle that is a frame: moving it carries what is entirely inside it (see [`Page::frame_contents`]). Means nothing on another
    /// shape. Part of file version 4.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub is_frame: bool,
}

/// Room a rect keeps between its text area and its border.
pub const RECT_INSET: f64 = 8.0;
/// Same on the left (left-aligned text) and on the top (top-aligned text): clears the rounded corner of a rect.
pub const RECT_CORNER_INSET: f64 = 16.0;

impl BoxObj {
    /// Area (local frame) in which the text is laid out.
    #[must_use]
    pub fn label_rect(&self) -> Rect {
        let (w, h) = (self.frame.w, self.frame.h);
        let (hw, hh) = (w / 2.0, h / 2.0);
        match self.geom {
            BoxGeom::Text => Rect::new(-hw + 3.0, -hh, (w - 6.0).max(1.0), h),
            BoxGeom::Sticky => Rect::new(-hw + 14.0, -hh + 14.0, (w - 28.0).max(1.0), (h - 28.0).max(1.0)),
            BoxGeom::Ellipse => Rect::new(-hw * 0.7, -hh * 0.7, w * 0.7, h * 0.7),
            // inscribed rectangle (0.6 + 0.4 = 1): wide rather than tall, so that a word is not split
            BoxGeom::Diamond => Rect::new(-hw * 0.6, -hh * 0.4, w * 0.6, h * 0.4),
            BoxGeom::Triangle => Rect::new(-hw * 0.5, -hh * 0.1, w * 0.5, h * 0.5),
            BoxGeom::Rect => {
                // text hugging the top or left border (a frame title) is pushed further in, to clear the rounded corner
                let left = if self.label.align == Align::Left { RECT_CORNER_INSET } else { RECT_INSET };
                let top = if self.label.valign == VAlign::Top { RECT_CORNER_INSET } else { RECT_INSET };
                Rect::new(-hw + left, -hh + top, (w - left - RECT_INSET).max(1.0), (h - top - RECT_INSET).max(1.0))
            }
        }
    }

    /// Text layout inside [`BoxObj::label_rect`].
    pub fn layout(&self, m: &dyn Measurer) -> TextLayout {
        let wrap = (self.geom != BoxGeom::Text).then(|| self.label_rect().w);
        layout_rich(&self.label.text, wrap, m, self.label.family, self.label.size)
    }

    /// Fits the size of a free text to its content; grows the other shapes when the text overflows.
    pub fn fit(&mut self, m: &dyn Measurer) {
        let lay = self.layout(m);
        if self.geom == BoxGeom::Text {
            self.frame.w = (lay.width.ceil() + 6.0).max(12.0);
            self.frame.h = lay.height.max(self.label.line_height());
        } else if !self.label.text.is_empty() {
            let avail = self.label_rect().h;
            if lay.height > avail {
                let ratio = match self.geom {
                    BoxGeom::Ellipse => 0.7,
                    BoxGeom::Diamond => 0.4,
                    BoxGeom::Triangle => 0.5,
                    _ => 1.0,
                };
                self.frame.h += (lay.height - avail) / ratio;
            }
        }
    }
}

/// Image placed on the board.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ImageObj {
    pub frame: Frame,
    pub asset: AssetId,
    /// LaTeX source when the image is a typeset formula (the image is then a white SVG tinted by the stroke color).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latex: Option<String>,
    /// The image is a white SVG (formula or monochrome icon) that is tinted with the object's stroke color.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub mono: bool,
    /// Color replacements applied to a (non tinted) SVG: ordered pairs (original color, new color).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub recolor: Vec<(Color, Color)>,
}

impl ImageObj {
    /// The replacements as plain RGB pairs for [`crate::svgcolor::apply_recolor`]; `Ink` resolves to `ink` and cannot be an original.
    #[must_use]
    pub fn recolor_map(&self, ink: Rgb) -> Vec<(Rgb, Rgb)> {
        let rgb = |c: Color| match c {
            Color::Ink => ink,
            Color::Rgb(r, g, b) => (r, g, b),
        };
        self.recolor.iter().filter(|(from, _)| *from != Color::Ink).map(|&(from, to)| (rgb(from), rgb(to))).collect()
    }

    /// Is the image tinted with the stroke color (formula or monochrome icon)?
    #[must_use]
    pub fn is_tinted(&self) -> bool {
        self.mono || self.latex.is_some()
    }

    /// Bytes of the image as exported to other formats: a tinted SVG (white) gets the `stroke` color, then the `recolor`
    /// replacements apply (`Ink` as a new color is the `stroke` color); anything else is unchanged.
    #[must_use]
    pub fn export_bytes<'a>(&self, mime: &str, data: &'a [u8], stroke: (u8, u8, u8)) -> std::borrow::Cow<'a, [u8]> {
        if mime != "image/svg+xml" || (!self.is_tinted() && self.recolor.is_empty()) {
            return std::borrow::Cow::Borrowed(data);
        }
        let mut bytes = data.to_vec();
        if self.is_tinted() {
            let hex = format!("#{:02x}{:02x}{:02x}", stroke.0, stroke.1, stroke.2);
            bytes = String::from_utf8_lossy(&bytes).replace("#ffffff", &hex).into_bytes();
        }
        if !self.recolor.is_empty() {
            bytes = crate::svgcolor::apply_recolor(&bytes, &self.recolor_map(stroke));
        }
        std::borrow::Cow::Owned(bytes)
    }
}

/// Freehand stroke (points in world coordinates).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PenObj {
    pub pts: Arc<Vec<Pt>>,
    #[serde(default)]
    pub highlighter: bool,
    /// Pen pressure (0..1) for each point: variable-width stroke. `None`: constant width.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pressures: Option<Arc<Vec<f32>>>,
    /// Arrowhead at the last point of the stroke.
    #[serde(default, skip_serializing_if = "is_no_head")]
    pub head_end: Arrowhead,
}

#[allow(clippy::trivially_copy_pass_by_ref, reason = "the signature serde asks of `skip_serializing_if`")]
fn is_no_head(h: &Arrowhead) -> bool {
    *h == Arrowhead::None
}

impl PenObj {
    /// Arrowhead at the end of the stroke as `(tip, from, size)`, placed on the line as drawn (the smoothed path, see [`PenObj::head_on`]).
    #[must_use]
    pub fn head_at_end(&self, width: f64) -> Option<(Pt, Pt, f64)> {
        if self.head_end == Arrowhead::None {
            return None;
        }
        self.head_on(&crate::pen::smooth(&self.pts, None, 4).0, width)
    }

    /// Arrowhead at the end of `drawn` (the path actually drawn: the screen and the export both end on the last raw point) as
    /// `(tip, from, size)`, with `from` at one head length behind the tip along the direction of the stroke. That direction is the chord of the
    /// stretch from 3.5 to 0.5 head lengths before the end, measured along the path: the jitter averages out and the hook of a hand lifting the pen
    /// (the last half head length) is ignored. `None` without head or with a degenerate stroke.
    #[must_use]
    pub fn head_on(&self, drawn: &[Pt], width: f64) -> Option<(Pt, Pt, f64)> {
        if self.head_end == Arrowhead::None || drawn.len() < 2 {
            return None;
        }
        let tip = *drawn.last()?;
        let mut cum = vec![0.0];
        for w in drawn.windows(2) {
            cum.push(cum[cum.len() - 1] + w[0].dist(w[1]));
        }
        let len = cum[cum.len() - 1];
        if len <= 0.0 {
            return None;
        }
        let size = base_head_size(width).min((len * 0.4).max(4.0));
        let at = |s: f64| {
            let s = s.clamp(0.0, len);
            let i = cum.partition_point(|c| *c < s).clamp(1, drawn.len() - 1);
            let (a, b) = (cum[i - 1], cum[i]);
            drawn[i - 1].lerp(drawn[i], if b > a { (s - a) / (b - a) } else { 0.0 })
        };
        let chord = at(len - size * 0.5) - at(len - size * 3.5);
        let dir = if chord.dist(Pt::new(0.0, 0.0)) > 1e-9 { chord } else { tip - drawn[0] };
        (dir.dist(Pt::new(0.0, 0.0)) > 1e-9).then(|| (tip, tip - dir.normalized() * size, size))
    }

    /// Length of the end of `drawn` that the head hides and that is therefore not drawn (see [`crate::pen::trim_end`]): the line stops under the
    /// head, not at its tip. Triangle: a little inside its base; open arrow: its round cap stops at the apex; dot: its center; bar: nothing.
    #[must_use]
    pub fn head_cut(&self, drawn: &[Pt], width: f64) -> f64 {
        let Some((_, _, size)) = self.head_on(drawn, width) else { return 0.0 };
        match self.head_end {
            Arrowhead::Triangle => size * 0.75,
            Arrowhead::Arrow => width * 0.5,
            Arrowhead::Dot => size * 0.4,
            Arrowhead::Bar | Arrowhead::None => 0.0,
        }
    }
}

/// Table of cells (rows × columns), each cell containing rich text.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Table {
    pub origin: Pt,
    pub col_w: Vec<f64>,
    pub row_h: Vec<f64>,
    /// Cells in row-by-row order.
    pub cells: Vec<RichText>,
    #[serde(default)]
    pub header: bool,
    #[serde(default)]
    pub family: FontFamily,
    pub size: f64,
}

impl Table {
    #[must_use]
    pub fn new(origin: Pt, rows: usize, cols: usize) -> Self {
        let (rows, cols) = (rows.max(1), cols.max(1));
        Self {
            origin,
            col_w: vec![140.0; cols],
            row_h: vec![44.0; rows],
            cells: vec![RichText::default(); rows * cols],
            header: true,
            family: FontFamily::Sans,
            size: 18.0,
        }
    }
    #[must_use]
    pub fn rows(&self) -> usize {
        self.row_h.len()
    }
    #[must_use]
    pub fn cols(&self) -> usize {
        self.col_w.len()
    }
    #[must_use]
    pub fn rect(&self) -> Rect {
        Rect::new(self.origin.x, self.origin.y, self.col_w.iter().sum(), self.row_h.iter().sum())
    }
    #[must_use]
    pub fn cell(&self, r: usize, c: usize) -> Option<&RichText> {
        (r < self.rows() && c < self.cols()).then(|| &self.cells[r * self.cols() + c])
    }
    pub fn cell_mut(&mut self, r: usize, c: usize) -> Option<&mut RichText> {
        let cols = self.cols();
        (r < self.rows() && c < cols).then(move || &mut self.cells[r * cols + c])
    }
    #[must_use]
    pub fn cell_rect(&self, r: usize, c: usize) -> Rect {
        let x = self.origin.x + self.col_w[..c].iter().sum::<f64>();
        let y = self.origin.y + self.row_h[..r].iter().sum::<f64>();
        Rect::new(x, y, self.col_w[c], self.row_h[r])
    }
    /// Cell located under a world point.
    #[must_use]
    pub fn cell_at(&self, p: Pt) -> Option<(usize, usize)> {
        if !self.rect().contains(p) {
            return None;
        }
        let (mut x, mut y) = (self.origin.x, self.origin.y);
        let col = self.col_w.iter().position(|w| {
            x += w;
            p.x <= x
        })?;
        let r = self.row_h.iter().position(|h| {
            y += h;
            p.y <= y
        })?;
        Some((r, col))
    }
    pub fn insert_row(&mut self, at: usize) {
        let at = at.min(self.rows());
        let cols = self.cols();
        self.row_h.insert(at, 44.0);
        for i in 0..cols {
            self.cells.insert(at * cols + i, RichText::default());
        }
    }
    pub fn insert_col(&mut self, at: usize) {
        let at = at.min(self.cols());
        let old_cols = self.cols();
        self.col_w.insert(at, 140.0);
        for r in (0..self.rows()).rev() {
            self.cells.insert(r * old_cols + at, RichText::default());
        }
    }
    pub fn remove_row(&mut self, at: usize) {
        if self.rows() > 1 && at < self.rows() {
            let cols = self.cols();
            self.cells.drain(at * cols..(at + 1) * cols);
            self.row_h.remove(at);
        }
    }
    pub fn remove_col(&mut self, at: usize) {
        if self.cols() > 1 && at < self.cols() {
            let cols = self.cols();
            for r in (0..self.rows()).rev() {
                self.cells.remove(r * cols + at);
            }
            self.col_w.remove(at);
        }
    }
}

/* ------------------------------------------------------------- Objets */

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Kind {
    Box(BoxObj),
    Pen(PenObj),
    Connector(Connector),
    Image(ImageObj),
    Table(Table),
}

fn default_layer() -> Id {
    Id::from("main")
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Object {
    pub id: Id,
    pub kind: Kind,
    #[serde(default)]
    pub style: Style,
    /// Group: objects sharing an id are selected together.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<Id>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub locked: bool,
    #[serde(default = "default_layer")]
    pub layer: Id,
    /// Page this object leads to (a click on its badge opens it). The page may have been deleted since: the link is then broken but kept.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<Id>,
    /// Web address this object opens, after a confirmation (`http` and `https` only, see [`crate::weburl`]). An object has a page link or an
    /// address, never both. Part of file version 4.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

impl Object {
    #[must_use]
    pub fn new(kind: Kind, style: Style) -> Self {
        Self { id: Id::new(), kind, style, group: None, locked: false, layer: default_layer(), link: None, url: None }
    }

    /// A rectangle marked as a frame.
    #[must_use]
    pub fn is_frame(&self) -> bool {
        matches!(&self.kind, Kind::Box(b) if b.is_frame && b.geom == BoxGeom::Rect)
    }

    /// Shape, note or text.
    #[must_use]
    pub fn new_box(geom: BoxGeom, frame: Frame, style: Style, label: Label) -> Self {
        Self::new(Kind::Box(BoxObj { geom, frame, label, lang: None, is_frame: false }), style)
    }

    #[must_use]
    pub fn new_pen(pts: Vec<Pt>, highlighter: bool, style: Style) -> Self {
        Self::new(Kind::Pen(PenObj { pts: Arc::new(pts), highlighter, pressures: None, head_end: Arrowhead::None }), style)
    }

    /// Stroke with pen pressure (one 0..1 value per point; ignored when the lengths differ).
    #[must_use]
    pub fn new_pen_with_pressure(pts: Vec<Pt>, pressures: Vec<f32>, highlighter: bool, style: Style) -> Self {
        let pressures = (pressures.len() == pts.len()).then(|| Arc::new(pressures));
        Self::new(Kind::Pen(PenObj { pts: Arc::new(pts), highlighter, pressures, head_end: Arrowhead::None }), style)
    }

    /// Frame for rectangular objects (shape, image, table).
    #[must_use]
    pub fn frame(&self) -> Option<Frame> {
        match &self.kind {
            Kind::Box(b) => Some(b.frame),
            Kind::Image(i) => Some(i.frame),
            Kind::Table(t) => Some(Frame::from_rect(t.rect())),
            _ => None,
        }
    }

    /// Connectors can attach to this object.
    #[must_use]
    pub fn is_attachable(&self) -> bool {
        self.frame().is_some()
    }

    /// Moves the object. The bound ends of a connector do not move (they follow their target).
    pub fn translate(&mut self, d: Pt) {
        match &mut self.kind {
            Kind::Box(b) => {
                b.frame.x += d.x;
                b.frame.y += d.y;
            }
            Kind::Image(i) => {
                i.frame.x += d.x;
                i.frame.y += d.y;
            }
            Kind::Pen(p) => Arc::make_mut(&mut p.pts).iter_mut().for_each(|q| *q = *q + d),
            Kind::Connector(c) => c.translate_free(d),
            Kind::Table(t) => t.origin = t.origin + d,
        }
    }

    /// Rotation around `c`. Returns `false` when the object cannot rotate (table).
    pub fn rotate_about(&mut self, c: Pt, a: f64) -> bool {
        match &mut self.kind {
            Kind::Box(BoxObj { frame, .. }) | Kind::Image(ImageObj { frame, .. }) => {
                let nc = frame.center().rotate(c, a);
                frame.x = nc.x - frame.w / 2.0;
                frame.y = nc.y - frame.h / 2.0;
                frame.angle += a;
                true
            }
            Kind::Pen(p) => {
                for q in Arc::make_mut(&mut p.pts).iter_mut() {
                    *q = q.rotate(c, a);
                }
                true
            }
            Kind::Connector(cn) => {
                cn.map_free(|q| q.rotate(c, a));
                true
            }
            Kind::Table(_) => false,
        }
    }

    /// Scaling relative to `o` (non-uniform stretching possible).
    pub fn scale_about(&mut self, o: Pt, sx: f64, sy: f64) {
        let map = |p: Pt| Pt::new(o.x + (p.x - o.x) * sx, o.y + (p.y - o.y) * sy);
        match &mut self.kind {
            Kind::Box(BoxObj { frame, .. }) | Kind::Image(ImageObj { frame, .. }) => {
                let nc = map(frame.center());
                frame.w = (frame.w * sx).abs();
                frame.h = (frame.h * sy).abs();
                frame.x = nc.x - frame.w / 2.0;
                frame.y = nc.y - frame.h / 2.0;
            }
            Kind::Pen(p) => Arc::make_mut(&mut p.pts).iter_mut().for_each(|q| *q = map(*q)),
            Kind::Connector(c) => c.map_free(map),
            Kind::Table(t) => {
                t.origin = map(t.origin);
                t.col_w.iter_mut().for_each(|w| *w = (*w * sx).abs().max(20.0));
                t.row_h.iter_mut().for_each(|h| *h = (*h * sy).abs().max(16.0));
            }
        }
    }
}

/* -------------------------------------------------------------- Pages */

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Layer {
    pub id: Id,
    pub name: String,
    pub visible: bool,
    pub locked: bool,
}

impl Layer {
    #[must_use]
    pub fn main() -> Self {
        Layer { id: default_layer(), name: "Layer 1".into(), visible: true, locked: false }
    }
}

/// Position and zoom of the view on a page.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct View {
    pub x: f64,
    pub y: f64,
    pub zoom: f64,
}
impl Default for View {
    fn default() -> Self {
        Self { x: 0.0, y: 0.0, zoom: 1.0 }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Page {
    pub id: Id,
    pub name: String,
    pub layers: Vec<Layer>,
    /// Drawing order: the last object is on top.
    pub objects: Vec<Object>,
    #[serde(default)]
    pub view: View,
}

impl Page {
    #[must_use]
    pub fn new(name: &str) -> Self {
        Self { id: Id::new(), name: name.to_owned(), layers: vec![Layer::main()], objects: Vec::new(), view: View::default() }
    }
    #[must_use]
    pub fn index_of(&self, id: &Id) -> Option<usize> {
        self.objects.iter().position(|o| &o.id == id)
    }
    #[must_use]
    pub fn get(&self, id: &Id) -> Option<&Object> {
        self.objects.iter().find(|o| &o.id == id)
    }
    #[must_use]
    pub fn layer(&self, id: &Id) -> Option<&Layer> {
        self.layers.iter().find(|l| &l.id == id)
    }
    #[must_use]
    pub fn is_visible(&self, o: &Object) -> bool {
        self.layer(&o.layer).is_none_or(|l| l.visible)
    }
    #[must_use]
    pub fn is_locked(&self, o: &Object) -> bool {
        o.locked || self.layer(&o.layer).is_some_and(|l| l.locked)
    }
    /// The objects that the frames among `ids` carry when they move: everything entirely inside a frame's box (arrows included when both
    /// ends are inside), and what the frames found that way carry in turn. Not the frames of `ids` themselves, nor what is in `ids`.
    /// Objects on a hidden layer are never carried, locked ones only with `with_locked` (a copy takes everything, a move leaves locked
    /// objects where they are).
    #[must_use]
    pub fn frame_contents(&self, ids: &[Id], with_locked: bool) -> Vec<Id> {
        // sets and a table by identifier: a page of tens of thousands of objects must not be searched object by object
        let by_id: HashMap<&Id, &Object> = self.objects.iter().map(|o| (&o.id, o)).collect();
        let get = |id: &Id| by_id.get(id).copied();
        let given: HashSet<&Id> = ids.iter().collect();
        let mut carried: HashSet<&Id> = HashSet::new();
        let mut frames: Vec<&Id> = ids.iter().filter(|id| get(id).is_some_and(Object::is_frame)).collect();
        while let Some(frame) = frames.pop() {
            let Some(Kind::Box(b)) = get(frame).map(|o| &o.kind) else { continue };
            let area = b.frame.aabb();
            for o in &self.objects {
                if &o.id == frame || given.contains(&o.id) || carried.contains(&o.id) || !self.is_visible(o) || (!with_locked && self.is_locked(o)) {
                    continue;
                }
                if area.contains_rect(&self.bounds_with(o, &get)) {
                    if o.is_frame() {
                        frames.push(&o.id);
                    }
                    carried.insert(&o.id);
                }
            }
        }
        // in the order of the page, so that the stacking is kept
        self.objects.iter().filter(|o| carried.contains(&o.id)).map(|o| o.id.clone()).collect()
    }

    /// Ids of the objects whose group is touched by `ids`.
    #[must_use]
    pub fn expand_groups(&self, ids: &[Id]) -> Vec<Id> {
        let groups: Vec<&Id> = self.objects.iter().filter(|o| ids.contains(&o.id)).filter_map(|o| o.group.as_ref()).collect();
        self.objects.iter().filter(|o| ids.contains(&o.id) || o.group.as_ref().is_some_and(|g| groups.contains(&g))).map(|o| o.id.clone()).collect()
    }
}

/* ------------------------------------------------------------ Document */

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BgPreset {
    White,
    Cream,
    Gray,
    Slate,
    Black,
    Green,
}

impl BgPreset {
    pub const ALL: [BgPreset; 6] = [BgPreset::White, BgPreset::Cream, BgPreset::Gray, BgPreset::Slate, BgPreset::Black, BgPreset::Green];
    #[must_use]
    pub fn rgb(self) -> (u8, u8, u8) {
        match self {
            BgPreset::White => (0xff, 0xff, 0xff),
            BgPreset::Cream => (0xfb, 0xf5, 0xe6),
            BgPreset::Gray => (0xe9, 0xec, 0xef),
            BgPreset::Slate => (0x26, 0x2b, 0x38),
            BgPreset::Black => (0x10, 0x11, 0x14),
            BgPreset::Green => (0x1e, 0x3a, 0x31),
        }
    }
    #[must_use]
    pub fn is_dark(self) -> bool {
        matches!(self, BgPreset::Slate | BgPreset::Black | BgPreset::Green)
    }
    #[must_use]
    pub fn hex(self) -> String {
        let (r, g, b) = self.rgb();
        format!("#{r:02x}{g:02x}{b:02x}")
    }
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            BgPreset::White => "White",
            BgPreset::Cream => "Cream",
            BgPreset::Gray => "Gray",
            BgPreset::Slate => "Slate",
            BgPreset::Black => "Black",
            BgPreset::Green => "Green board",
        }
    }
    /// Preset closest to any color.
    #[must_use]
    pub fn nearest(rgb: (u8, u8, u8)) -> BgPreset {
        let d = |p: BgPreset| {
            let c = p.rgb();
            let f = |a: u8, b: u8| (i32::from(a) - i32::from(b)).pow(2);
            f(c.0, rgb.0) + f(c.1, rgb.1) + f(c.2, rgb.2)
        };
        *BgPreset::ALL.iter().min_by_key(|p| d(**p)).unwrap_or(&BgPreset::White)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Pattern {
    None,
    Dots,
    Grid,
    Lines,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Background {
    pub preset: BgPreset,
    pub pattern: Pattern,
}
impl Default for Background {
    fn default() -> Self {
        Self { preset: BgPreset::White, pattern: Pattern::Dots }
    }
}

/// Binary asset (image) stored only once in the document.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Asset {
    pub mime: String,
    #[serde(with = "b64")]
    pub data: Arc<Vec<u8>>,
}

mod b64 {
    use base64::{Engine, engine::general_purpose::STANDARD};
    use serde::{Deserialize, Deserializer, Serializer};
    use std::sync::Arc;
    pub fn serialize<S: Serializer>(v: &Arc<Vec<u8>>, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&STANDARD.encode(v.as_slice()))
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Arc<Vec<u8>>, D::Error> {
        let s = String::deserialize(d)?;
        STANDARD.decode(s.as_bytes()).map(Arc::new).map_err(serde::de::Error::custom)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Document {
    pub name: String,
    #[serde(default)]
    pub background: Background,
    pub pages: Vec<Page>,
    #[serde(default)]
    pub assets: BTreeMap<AssetId, Asset>,
}

impl Default for Document {
    fn default() -> Self {
        Self::new("Untitled")
    }
}

impl Document {
    #[must_use]
    pub fn new(name: &str) -> Self {
        Self { name: name.to_owned(), background: Background::default(), pages: vec![Page::new("Page 1")], assets: BTreeMap::new() }
    }
    #[must_use]
    pub fn page(&self, id: &Id) -> Option<&Page> {
        self.pages.iter().find(|p| &p.id == id)
    }
    /// Stores an asset and returns its id; an identical asset (same type and bytes) already in the document is reused, so a board that repeats
    /// an icon stores and decodes it once.
    pub fn add_asset(&mut self, mime: &str, data: Vec<u8>) -> AssetId {
        if let Some((id, _)) = self.assets.iter().find(|(_, a)| a.data.len() == data.len() && a.mime == mime && **a.data == data) {
            return id.clone();
        }
        let id = Id::new();
        self.assets.insert(id.clone(), Asset { mime: mime.to_owned(), data: Arc::new(data) });
        id
    }
    /// Removes the assets that no object references any more.
    pub fn prune_assets(&mut self) {
        let used: std::collections::HashSet<&Id> =
            self.pages.iter().flat_map(|p| p.objects.iter()).filter_map(|o| if let Kind::Image(i) = &o.kind { Some(&i.asset) } else { None }).collect();
        let keep: Vec<Id> = self.assets.keys().filter(|k| used.contains(k)).cloned().collect();
        self.assets.retain(|k, _| keep.contains(k));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::num;
    use crate::text::ApproxMeasurer;

    #[test]
    fn ids_are_unique() {
        let ids: std::collections::HashSet<Id> = (0..5000).map(|_| Id::new()).collect();
        assert_eq!(ids.len(), 5000);
    }

    #[test]
    fn identical_assets_are_stored_once() {
        let mut d = Document::new("t");
        let a = d.add_asset("image/svg+xml", b"<svg/>".to_vec());
        let b = d.add_asset("image/svg+xml", b"<svg/>".to_vec());
        let other_type = d.add_asset("image/png", b"<svg/>".to_vec());
        let other_bytes = d.add_asset("image/svg+xml", b"<svg />".to_vec());
        assert_eq!(a, b, "same type and bytes: same asset");
        assert!(other_type != a && other_bytes != a);
        assert_eq!(d.assets.len(), 3);
    }

    #[test]
    fn tinted_svgs_take_the_stroke_color_on_export_and_others_are_untouched() {
        let svg = br##"<svg><path fill="#ffffff" stroke="#ffffff"/></svg>"##;
        let img = |mono, latex: Option<&str>| ImageObj {
            frame: Frame::new(0.0, 0.0, 10.0, 10.0),
            asset: AssetId::default(),
            latex: latex.map(str::to_owned),
            mono,
            recolor: Vec::new(),
        };
        let out = img(true, None).export_bytes("image/svg+xml", svg, (255, 0, 16));
        assert_eq!(String::from_utf8_lossy(&out), r##"<svg><path fill="#ff0010" stroke="#ff0010"/></svg>"##);
        assert!(img(false, Some("x")).is_tinted(), "formulas are tinted too");
        assert_eq!(&*img(false, None).export_bytes("image/svg+xml", svg, (1, 2, 3)), svg.as_slice(), "colored icons keep their colors");
        assert_eq!(&*img(true, None).export_bytes("image/png", svg, (1, 2, 3)), svg.as_slice(), "only SVG is recolored");
    }

    #[test]
    fn recolor_applies_on_export_and_round_trips_through_serde() {
        let svg = br##"<svg><path fill="#ff0000" stroke="#00ff00"/></svg>"##;
        let mut img = ImageObj { frame: Frame::new(0.0, 0.0, 10.0, 10.0), asset: AssetId::default(), latex: None, mono: false, recolor: Vec::new() };
        assert!(matches!(img.export_bytes("image/svg+xml", svg, (0, 0, 0)), std::borrow::Cow::Borrowed(_)), "no recolor: untouched");
        img.recolor = vec![(Color::rgb(255, 0, 0), Color::rgb(0, 0, 255)), (Color::rgb(0, 255, 0), Color::Ink)];
        let out = img.export_bytes("image/svg+xml", svg, (1, 2, 3));
        assert_eq!(String::from_utf8_lossy(&out), r##"<svg><path fill="#0000ff" stroke="#010203"/></svg>"##);
        assert_eq!(&*img.export_bytes("image/png", svg, (1, 2, 3)), svg.as_slice());
        let json = serde_json::to_string(&img).unwrap();
        assert!(json.contains(r##""recolor":[["#ff0000","#0000ff"],["#00ff00","ink"]]"##), "{json}");
        assert_eq!(serde_json::from_str::<ImageObj>(&json).unwrap(), img);
    }

    #[test]
    fn image_without_recolor_serializes_and_loads_as_before() {
        let old = r#"{"frame":{"x":0.0,"y":0.0,"w":1.0,"h":1.0,"angle":0.0},"asset":"ab"}"#;
        let img: ImageObj = serde_json::from_str(old).unwrap();
        assert!(img.recolor.is_empty());
        assert!(!serde_json::to_string(&img).unwrap().contains("recolor"));
    }

    #[test]
    fn diamond_label_is_not_split_mid_word() {
        /// 0.6 em per character: "Diamond" is 84 px wide at 20 px, wider than half of 160 px.
        struct Wide;
        impl Measurer for Wide {
            fn width(&self, s: &str, _: FontFamily, size: f64, _: bool) -> f64 {
                num::f64_of(s.chars().count()) * size * 0.6
            }
        }
        let b = BoxObj {
            geom: BoxGeom::Diamond,
            frame: Frame::new(0.0, 0.0, 160.0, 110.0),
            label: Label::new("Diamond", 20.0, Align::Center),
            lang: None,
            is_frame: false,
        };
        assert_eq!(b.layout(&Wide).lines.len(), 1, "a short word must stay on one line");
        let r = b.label_rect();
        let (hw, hh) = (80.0, 55.0);
        for (x, y) in [(r.x, r.y), (r.x + r.w, r.y), (r.x, r.y + r.h), (r.x + r.w, r.y + r.h)] {
            assert!(x.abs() / hw + y.abs() / hh <= 1.0 + 1e-9, "the text area stays inside the diamond");
        }
    }

    #[test]
    fn text_box_fits_content() {
        let mut b = BoxObj {
            geom: BoxGeom::Text,
            frame: Frame::new(0.0, 0.0, 1.0, 1.0),
            label: Label::new("Hello\nworld", 20.0, Align::Left),
            lang: None,
            is_frame: false,
        };
        b.fit(&ApproxMeasurer);
        assert!(b.frame.w > 40.0);
        assert!((b.frame.h - 2.0 * 26.0).abs() < 1e-9);
    }

    #[test]
    fn rect_grows_when_text_overflows() {
        let mut b = BoxObj {
            geom: BoxGeom::Rect,
            frame: Frame::new(0.0, 0.0, 100.0, 40.0),
            label: Label::new("a really long text that overflows", 20.0, Align::Center),
            lang: None,
            is_frame: false,
        };
        let before = b.frame.h;
        b.fit(&ApproxMeasurer);
        assert!(b.frame.h > before);
    }

    #[test]
    fn table_structure_edits() {
        let mut t = Table::new(Pt::ZERO, 2, 2);
        t.cell_mut(1, 1).unwrap().set_plain("x");
        t.insert_row(1);
        assert_eq!(t.rows(), 3);
        assert_eq!(t.cell(2, 1).unwrap().to_plain(), "x");
        t.insert_col(0);
        assert_eq!(t.cols(), 3);
        assert_eq!(t.cell(2, 2).unwrap().to_plain(), "x");
        t.remove_col(0);
        t.remove_row(1);
        assert_eq!((t.rows(), t.cols()), (2, 2));
        assert_eq!(t.cell(1, 1).unwrap().to_plain(), "x");
        assert_eq!(t.cell_at(Pt::new(150.0, 50.0)), Some((1, 1)));
        assert_eq!(t.cell_at(Pt::new(-5.0, 5.0)), None);
    }

    #[test]
    fn rotate_and_scale_box() {
        let mut o = Object::new_box(BoxGeom::Rect, Frame::new(0.0, 0.0, 100.0, 50.0), Style::default(), Label::default());
        o.rotate_about(Pt::new(50.0, 25.0), 0.5);
        let f = o.frame().unwrap();
        assert!((f.angle - 0.5).abs() < 1e-12);
        assert!(f.center().dist(Pt::new(50.0, 25.0)) < 1e-9);
        o.scale_about(Pt::new(50.0, 25.0), 2.0, 2.0);
        assert!((o.frame().unwrap().w - 200.0).abs() < 1e-9);
    }

    #[test]
    fn pen_is_copy_on_write() {
        let mut a = Object::new_pen(vec![Pt::ZERO, Pt::new(1.0, 1.0)], false, Style::default());
        let b = a.clone();
        a.translate(Pt::new(5.0, 5.0));
        let (Kind::Pen(pa), Kind::Pen(pb)) = (&a.kind, &b.kind) else { panic!() };
        assert_eq!(pa.pts[0], Pt::new(5.0, 5.0));
        assert_eq!(pb.pts[0], Pt::ZERO);
    }

    #[test]
    fn pen_head_is_serialized_only_when_set() {
        let pts = vec![Pt::ZERO, Pt::new(50.0, 0.0)];
        let mut o = Object::new_pen(pts, false, Style::default());
        assert!(!serde_json::to_string(&o.kind).unwrap().contains("head_end"));
        let Kind::Pen(p) = &mut o.kind else { unreachable!() };
        p.head_end = Arrowhead::Triangle;
        let json = serde_json::to_string(&o.kind).unwrap();
        assert!(json.contains("head_end"));
        assert_eq!(serde_json::from_str::<Kind>(&json).unwrap(), o.kind);
        let old = r#"{"type":"pen","pts":[{"x":0.0,"y":0.0},{"x":5.0,"y":0.0}]}"#;
        let Kind::Pen(p) = serde_json::from_str::<Kind>(old).unwrap() else { panic!() };
        assert_eq!(p.head_end, Arrowhead::None);
    }

    #[test]
    fn pen_head_of_a_straight_stroke_is_exact() {
        let pts: Vec<Pt> = (0..=20).map(|i| Pt::new(f64::from(i) * 5.0, 0.0)).collect();
        let Kind::Pen(mut p) = Object::new_pen(pts, false, Style::default()).kind else { unreachable!() };
        assert!(p.head_at_end(2.0).is_none());
        p.head_end = Arrowhead::Triangle;
        let (tip, from, size) = p.head_at_end(2.0).unwrap();
        assert_eq!(tip, Pt::new(100.0, 0.0));
        assert!((size - 12.0).abs() < 1e-9);
        assert!((from.x - 88.0).abs() < 1e-9 && from.y.abs() < 1e-9, "{from:?}");
    }

    #[test]
    fn pen_line_stops_under_its_head() {
        let pts: Vec<Pt> = (0..=20).map(|i| Pt::new(f64::from(i) * 5.0, 0.0)).collect();
        let Kind::Pen(mut p) = Object::new_pen(pts, false, Style::default()).kind else { unreachable!() };
        let pr = vec![0.5f32; 21];
        let end_of = |p: &PenObj| {
            let (sm, pr) = crate::pen::smooth(&p.pts, Some(&pr), 4);
            let (t, tp) = crate::pen::trim_end(&sm, &pr, p.head_cut(&sm, 2.0));
            (t.last().unwrap().x, tp.len() == t.len())
        };
        assert!((end_of(&p).0 - 100.0).abs() < 1e-9, "no head: untouched");
        p.head_end = Arrowhead::Bar;
        assert!((end_of(&p).0 - 100.0).abs() < 1e-9, "bar: untouched");
        p.head_end = Arrowhead::Triangle; // size 12: ends inside the base (tip - size)
        let (x, ok) = end_of(&p);
        assert!(x < 100.0 - 12.0 + 3.1 && x > 100.0 - 12.0, "{x}");
        assert!(ok, "pressures follow the cut");
        p.head_end = Arrowhead::Dot; // center of the dot: tip - 0.4 size
        assert!((end_of(&p).0 - (100.0 - 4.8)).abs() < 1e-9);
        p.head_end = Arrowhead::Arrow;
        assert!((end_of(&p).0 - 99.0).abs() < 1e-9);
    }

    #[test]
    fn pen_head_ignores_jitter_and_the_final_hook() {
        // main direction 20 degrees below the x axis, with jitter, then a hook at the end
        let a = 20f64.to_radians();
        let mut pts: Vec<Pt> = (0..=40)
            .map(|i| {
                let (t, j) = (f64::from(i) * 4.0, if i % 2 == 0 { 1.2 } else { -1.2 });
                Pt::new(t * a.cos() - j * a.sin(), t * a.sin() + j * a.cos())
            })
            .collect();
        let last = *pts.last().unwrap();
        pts.extend([Pt::new(last.x + 2.0, last.y + 4.0), Pt::new(last.x + 1.0, last.y + 8.0)]); // the pen is lifted with a hook
        let Kind::Pen(mut p) = Object::new_pen(pts, false, Style::default()).kind else { unreachable!() };
        p.head_end = Arrowhead::Arrow;
        let (tip, from, _) = p.head_at_end(3.0).unwrap();
        let d = tip - from;
        assert!((d.y.atan2(d.x) - a).abs().to_degrees() < 6.0, "{}", d.y.atan2(d.x).to_degrees());
    }

    fn framed(page: &mut Page, id: &str, x: f64, y: f64, w: f64, h: f64, is_frame: bool) {
        let mut o = Object::new_box(BoxGeom::Rect, Frame::new(x, y, w, h), Style::default(), Label::default());
        o.id = Id::from(id);
        if let Kind::Box(b) = &mut o.kind {
            b.is_frame = is_frame;
        }
        page.objects.push(o);
    }

    fn ids(v: &[Id]) -> Vec<String> {
        v.iter().map(|i| i.0.clone()).collect()
    }

    #[test]
    fn a_frame_carries_what_is_entirely_inside_it_nested_frames_included() {
        let mut p = Page::new("p");
        framed(&mut p, "outer", 0.0, 0.0, 600.0, 400.0, true);
        framed(&mut p, "inner", 50.0, 50.0, 300.0, 200.0, true);
        framed(&mut p, "deep", 80.0, 80.0, 40.0, 40.0, false);
        framed(&mut p, "beside", 400.0, 50.0, 100.0, 100.0, false);
        framed(&mut p, "half", 550.0, 50.0, 100.0, 100.0, false);
        framed(&mut p, "outside", 700.0, 0.0, 50.0, 50.0, false);
        let outer = [Id::from("outer")];
        let mut got = ids(&p.frame_contents(&outer, true));
        got.sort_unstable();
        assert_eq!(got, ["beside", "deep", "inner"], "half in and outside stay where they are");
        let inner = [Id::from("inner")];
        assert_eq!(ids(&p.frame_contents(&inner, true)), ["deep"]);
        // a plain rectangle carries nothing, and a selected frame's content is not repeated
        let plain = [Id::from("beside")];
        assert!(p.frame_contents(&plain, true).is_empty());
        let both = [Id::from("outer"), Id::from("inner")];
        let mut got = ids(&p.frame_contents(&both, true));
        got.sort_unstable();
        assert_eq!(got, ["beside", "deep"]);
    }

    #[test]
    fn locked_hidden_and_the_frame_itself_are_not_carried_when_moving() {
        let mut p = Page::new("p");
        framed(&mut p, "frame", 0.0, 0.0, 400.0, 300.0, true);
        framed(&mut p, "free", 10.0, 10.0, 50.0, 50.0, false);
        framed(&mut p, "locked", 100.0, 10.0, 50.0, 50.0, false);
        framed(&mut p, "hidden", 200.0, 10.0, 50.0, 50.0, false);
        p.objects[2].locked = true;
        p.layers.push(Layer { id: Id::from("off"), name: "Off".into(), visible: false, locked: false });
        p.objects[3].layer = Id::from("off");
        let frame = [Id::from("frame")];
        assert_eq!(ids(&p.frame_contents(&frame, false)), ["free"], "only what can be moved");
        let mut all = ids(&p.frame_contents(&frame, true));
        all.sort_unstable();
        assert_eq!(all, ["free", "locked"], "a copy takes the locked ones too, never what is on a hidden layer");
    }

    #[test]
    fn a_bound_arrow_inside_a_frame_is_content_and_one_that_leaves_it_is_not() {
        use crate::connector::{Connector, End};
        let mut p = Page::new("p");
        framed(&mut p, "frame", 0.0, 0.0, 400.0, 300.0, true);
        framed(&mut p, "a", 20.0, 20.0, 50.0, 50.0, false);
        framed(&mut p, "b", 200.0, 20.0, 50.0, 50.0, false);
        framed(&mut p, "far", 600.0, 20.0, 50.0, 50.0, false);
        let mut inside = Object::new(Kind::Connector(Connector::new(End::bound(Id::from("a")), End::bound(Id::from("b")))), Style::default());
        inside.id = Id::from("inside");
        let mut leaving = Object::new(Kind::Connector(Connector::new(End::bound(Id::from("b")), End::bound(Id::from("far")))), Style::default());
        leaving.id = Id::from("leaving");
        p.objects.extend([inside, leaving]);
        let mut got = ids(&p.frame_contents(&[Id::from("frame")], true));
        got.sort_unstable();
        assert_eq!(got, ["a", "b", "inside"]);
    }

    #[test]
    fn only_a_rectangle_is_a_frame() {
        let mut p = Page::new("p");
        framed(&mut p, "r", 0.0, 0.0, 10.0, 10.0, true);
        assert!(p.objects[0].is_frame());
        if let Kind::Box(b) = &mut p.objects[0].kind {
            b.geom = BoxGeom::Ellipse;
        }
        assert!(!p.objects[0].is_frame(), "the mark means nothing on another shape");
    }
}
