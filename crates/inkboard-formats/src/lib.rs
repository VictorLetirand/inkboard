//! `inkboard-formats`: exchange with other tools.
//!
//! | Format | Import | Export |
//! |---|---|---|
//! | Prototype web (`.tableau.json` v1) | yes | – |
//! | draw.io (`.drawio`, compressed or not) | yes | yes |
//! | Excalidraw (`.excalidraw`) | yes | yes |
//! | JSON Canvas (`.canvas`) | yes | yes |
//! | Mermaid (flowchart, stateDiagram, sequenceDiagram) | yes | – |
// Test code counts, casts and compares freely: these `clippy::pedantic` lints are for the code that ships.
#![cfg_attr(
    test,
    allow(
        clippy::cast_precision_loss,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_lossless,
        clippy::float_cmp,
        clippy::many_single_char_names,
        clippy::similar_names,
        clippy::assert_is_empty,
        clippy::default_trait_access,
        clippy::format_collect,
        clippy::format_push_string,
        clippy::too_many_lines,
        clippy::items_after_statements,
        clippy::needless_raw_string_hashes,
        clippy::needless_pass_by_value,
        clippy::explicit_iter_loop,
        clippy::needless_for_each,
        clippy::collapsible_else_if,
        clippy::single_match_else,
        clippy::manual_assert,
        clippy::redundant_closure_for_method_calls,
        clippy::unnested_or_patterns,
        clippy::range_plus_one,
        clippy::clone_on_copy,
        clippy::match_same_arms,
        clippy::struct_excessive_bools
    )
)]

pub mod common;
pub mod drawio;
pub mod excalidraw;
pub mod jsoncanvas;
pub mod legacy;
pub mod math;
pub mod mermaid;
pub mod mermaid_export;
#[cfg(not(target_arch = "wasm32"))]
pub mod pdf_import;
pub mod raster;
mod xml;

pub use common::{FormatError, IconResolver, Imported, NoIcons, Report};

use inkboard_core::text::Measurer;

/// Formats reconnus.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Native,
    Legacy,
    DrawIo,
    Excalidraw,
    JsonCanvas,
    Mermaid,
}

/// Guesses the format from the file name and its beginning. Native boards (`.inkboard`, `.inkboard.json`, `.tableau.json`, or any
/// `.json`) are recognized by their `format` field, not by the extension.
pub fn detect(file_name: &str, content: &str) -> Option<Format> {
    let content = inkboard_core::serial::strip_bom(content);
    let ext = file_name.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    match ext.as_str() {
        "drawio" => return Some(Format::DrawIo),
        "excalidraw" => return Some(Format::Excalidraw),
        "canvas" => return Some(Format::JsonCanvas),
        "mmd" | "mermaid" => return Some(Format::Mermaid),
        _ => {}
    }
    let head = content.trim_start();
    if head.starts_with('<') {
        return Some(Format::DrawIo);
    }
    if head.starts_with('{') {
        let v: serde_json::Value = serde_json::from_str(content).ok()?;
        if v.get("type").and_then(|t| t.as_str()) == Some("excalidraw") {
            return Some(Format::Excalidraw);
        }
        if v.get("format").and_then(|t| t.as_str()).is_some_and(inkboard_core::serial::is_native_format) {
            return Some(Format::Native);
        }
        if v.get("nodes").is_some() && v.get("objects").is_none() {
            return Some(Format::JsonCanvas);
        }
        if v.get("objects").is_some() {
            return Some(Format::Legacy);
        }
        return None;
    }
    let first = head.lines().next().unwrap_or("").trim_start();
    ["flowchart", "graph", "stateDiagram", "sequenceDiagram"].iter().any(|k| first.starts_with(k)).then_some(Format::Mermaid)
}

/// Opens content in any recognized format.
///
/// # Errors
///
/// [`FormatError`] when the format is not recognized or the content is invalid for it.
pub fn import_any(file_name: &str, content: &str, m: &dyn Measurer) -> Result<Imported, FormatError> {
    import_any_with_icons(file_name, content, m, &NoIcons)
}

/// Like [`import_any`], resolving the built-in icons of draw.io (`image=img/lib/...`) in `icons` (e.g. an `inkboard_icons::Library`).
///
/// # Errors
///
/// Same as [`import_any`].
pub fn import_any_with_icons(file_name: &str, content: &str, m: &dyn Measurer, icons: &dyn IconResolver) -> Result<Imported, FormatError> {
    let content = inkboard_core::serial::strip_bom(content);
    let base = file_name.rsplit(['/', '\\']).next().unwrap_or(file_name);
    let base = base.split('.').next().unwrap_or(base);
    match detect(file_name, content).ok_or(FormatError::Unknown)? {
        Format::Native => {
            Ok(Imported { doc: inkboard_core::serial::from_json(content).map_err(|e| FormatError::Invalid(e.to_string()))?, report: Report::default() })
        }
        Format::Legacy => legacy::import(content),
        Format::DrawIo => drawio::import_with_icons(content, base, m, icons),
        Format::Excalidraw => excalidraw::import(content, base, m),
        Format::JsonCanvas => jsoncanvas::import(content, base, m),
        Format::Mermaid => mermaid::import(content, base, m),
    }
}

/// Example documents used by the tests.
#[cfg(test)]
pub(crate) fn sample_document() -> inkboard_core::Document {
    use inkboard_core::*;
    let mut doc = inkboard_core::Document::new("Example");
    let mut lab = Label::new("Start\nline 2", 20.0, Align::Center);
    lab.text.restyle(0, 5, |s| s.bold = true);
    let a = Object::new_box(
        BoxGeom::Rect,
        Frame::new(100.0, 100.0, 160.0, 90.0),
        Style { fill: Some(Color::rgb(165, 216, 255)), stroke: Color::rgb(25, 113, 194), roundness: 0.45, ..Default::default() },
        lab,
    );
    let b = Object::new_box(
        BoxGeom::Ellipse,
        Frame { x: 400.0, y: 100.0, w: 140.0, h: 90.0, angle: 0.3 },
        Style { dash: Dash::Dashed, ..Default::default() },
        Label::new("End", 20.0, Align::Center),
    );
    let c = Object::new_box(BoxGeom::Diamond, Frame::new(250.0, 260.0, 140.0, 100.0), Style::default(), Label::new("Choice?", 20.0, Align::Center));
    let table = Object::new_box(
        BoxGeom::Triangle,
        Frame::new(450.0, 260.0, 100.0, 90.0),
        Style { fill: Some(Color::rgb(255, 201, 201)), ..Default::default() },
        Label::default(),
    );
    let note = Object::new_box(
        BoxGeom::Sticky,
        Frame::new(100.0, 260.0, 130.0, 130.0),
        Style { fill: Some(Color::rgb(255, 216, 168)), width: 0.0, ..Default::default() },
        Label::new("Note", 20.0, Align::Center),
    );
    let mut x = Object::new_box(
        BoxGeom::Text,
        Frame::new(600.0, 100.0, 10.0, 10.0),
        Style { width: 0.0, ..Default::default() },
        Label::new("Free title", 28.0, Align::Left),
    );
    if let Kind::Box(bx) = &mut x.kind {
        bx.fit(&ApproxMeasurer);
    }
    let mut conn = Connector::new(End::bound(a.id.clone()), End::bound(b.id.clone()));
    conn.label = Some(Label::new("yes", 14.0, Align::Center));
    let link = Object::new(Kind::Connector(conn), Style { stroke: Color::rgb(224, 49, 49), width: 2.5, ..Default::default() });
    let free = Object::new(Kind::Connector(Connector::new(End::bound(c.id.clone()), End::free(Pt::new(300.0, 480.0)))), Style::default());
    let pen = Object::new_pen(vec![Pt::new(100.0, 450.0), Pt::new(150.0, 470.0), Pt::new(200.0, 440.0), Pt::new(260.0, 480.0)], false, Style::default());
    let aid = doc.add_asset("image/png", vec![137, 80, 78, 71, 13, 10, 26, 10, 1, 2, 3]);
    let img = Object::new(
        Kind::Image(ImageObj { frame: Frame::new(650.0, 300.0, 80.0, 60.0), asset: aid, latex: None, mono: false, recolor: Vec::new() }),
        Style { width: 0.0, ..Default::default() },
    );
    doc.pages[0].objects.extend([a, b, c, table, note, x, link, free, pen, img]);
    doc
}
