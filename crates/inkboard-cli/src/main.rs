//! `ink`: command-line conversion between the whiteboard formats.
//!
//! ```text
//! ink convert schema.mmd schema.drawio
//! ink convert tableau.inkboard schema.mmd
//! ink convert ancien.inkboard.json nouveau.inkboard
//! ink info schema.drawio
//! ink check tableau.inkboard [--json]
//! ink diff avant.inkboard apres.inkboard [--json]
//! ```

use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};
use inkboard_core::num;
use inkboard_core::svg::{SvgOptions, export as export_svg};
use inkboard_core::text::ApproxMeasurer;
use inkboard_core::{Document, Kind};
use inkboard_formats::import_any;
use std::path::{Path, PathBuf};

#[derive(Parser)]
#[command(name = "ink", version, about = "Converts whiteboards between formats (draw.io, Excalidraw, JSON Canvas, Mermaid, SVG).")]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Converts a file. Input: .inkboard (or the older .inkboard.json), .json (prototype), .drawio, .excalidraw, .canvas, .mmd.
    /// Output (by extension): .inkboard, .drawio, .excalidraw, .canvas, .mmd (Mermaid flowchart of one page), .svg, .png, .pdf.
    Convert {
        input: PathBuf,
        output: PathBuf,
        /// Page number to export (from 1) for single-page formats.
        #[arg(long, default_value_t = 1)]
        page: usize,
    },
    /// Shows a summary of a file's content.
    Info { input: PathBuf },
    /// Looks for layout problems page by page (overlaps, text that overflows, arrows through shapes...). Exit code 0: none, 1: some, 2: the
    /// file could not be read. Writes nothing.
    Check {
        input: PathBuf,
        /// Print the result as JSON.
        #[arg(long)]
        json: bool,
    },
    /// Compares two boards by page and object identifier. Exit code 0: identical, 1: different, 2: a file could not be read. Writes nothing.
    Diff {
        before: PathBuf,
        after: PathBuf,
        /// Print the result as JSON.
        #[arg(long)]
        json: bool,
    },
    /// Generates a large board (shapes, strokes, bound connectors) to measure performance.
    Bench { count: usize, output: PathBuf },
}

fn read(path: &Path) -> Result<(Document, String)> {
    let content = std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
    let imported = import_any(name, &content, &ApproxMeasurer).with_context(|| format!("opening {name}"))?;
    let summary = imported.report.summary();
    Ok((imported.doc, summary))
}

fn main() -> Result<()> {
    match Cli::parse().cmd {
        Cmd::Bench { count, output } => {
            let doc = bench_document(count);
            inkboard_core::serial::save(&doc, &output).with_context(|| format!("writing {}", output.display()))?;
            println!("{} objects → {}", doc.pages[0].objects.len(), output.display());
            Ok(())
        }
        Cmd::Check { input, json } => finish(run_check(&input, json)),
        Cmd::Diff { before, after, json } => finish(run_diff(&before, &after, json)),
        Cmd::Info { input } => {
            let (doc, report) = read(&input)?;
            println!("{} — {} page(s)", doc.name, doc.pages.len());
            for p in &doc.pages {
                let (mut boxes, mut pens, mut conns, mut imgs, mut tables) = (0, 0, 0, 0, 0);
                for o in &p.objects {
                    match o.kind {
                        Kind::Box(_) => boxes += 1,
                        Kind::Pen(_) => pens += 1,
                        Kind::Connector(_) => conns += 1,
                        Kind::Image(_) => imgs += 1,
                        Kind::Table(_) => tables += 1,
                    }
                }
                println!("  \"{}\": {boxes} shape(s), {conns} connector(s), {pens} stroke(s), {imgs} image(s), {tables} table(s)", p.name);
            }
            if !report.is_empty() {
                println!("  note: {report}");
            }
            Ok(())
        }
        Cmd::Convert { input, output, page } => {
            let (doc, report) = read(&input)?;
            let idx = page.checked_sub(1).filter(|i| *i < doc.pages.len()).with_context(|| format!("page {page} does not exist (1 to {})", doc.pages.len()))?;
            let out_name = output.file_name().and_then(|n| n.to_str()).unwrap_or("").to_ascii_lowercase();
            let ext = output.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
            let text = if inkboard_core::serial::is_native_name(&out_name) || ext == "wb" {
                inkboard_core::serial::to_json(&doc, true)
            } else if ext == "drawio" {
                inkboard_formats::drawio::export(&doc, &ApproxMeasurer)
            } else if ext == "excalidraw" {
                inkboard_formats::excalidraw::export(&doc, &doc.pages[idx], &ApproxMeasurer)
            } else if ext == "canvas" {
                let (json, dropped) = inkboard_formats::jsoncanvas::export(&doc.pages[idx]);
                if dropped > 0 {
                    eprintln!("note: {dropped} element(s) that cannot be represented in JSON Canvas were skipped");
                }
                json
            } else if ext == "mmd" || ext == "mermaid" {
                let out = inkboard_formats::mermaid_export::export(&doc.pages[idx]);
                if out.nodes == 0 {
                    bail!("the page has no shape: nothing to export");
                }
                if out.skipped.total() > 0 {
                    eprintln!("note: left out of the Mermaid flowchart: {}", out.skipped.summary());
                }
                if out.approximated > 0 {
                    eprintln!("note: {} shape(s) with no Mermaid equivalent were written as rectangles", out.approximated);
                }
                out.text
            } else if ext == "png" {
                let svg = export_svg(&doc, &doc.pages[idx], None, &ApproxMeasurer, &SvgOptions::default()).context("the page is empty: nothing to export")?;
                let png = inkboard_formats::raster::svg_to_png(&svg, 2.0)?;
                inkboard_core::serial::write_atomic(&output, &png).with_context(|| format!("writing {}", output.display()))?;
                println!("{} → {}", input.display(), output.display());
                return Ok(());
            } else if ext == "pdf" {
                let svg = export_svg(&doc, &doc.pages[idx], None, &ApproxMeasurer, &SvgOptions::default()).context("the page is empty: nothing to export")?;
                let pdf = inkboard_formats::raster::svg_to_pdf(&svg)?;
                inkboard_core::serial::write_atomic(&output, &pdf).with_context(|| format!("writing {}", output.display()))?;
                println!("{} → {}", input.display(), output.display());
                return Ok(());
            } else if ext == "svg" {
                export_svg(&doc, &doc.pages[idx], None, &ApproxMeasurer, &SvgOptions::default()).context("the page is empty: nothing to export")?
            } else {
                bail!("unrecognized output extension: {out_name} (expected: .inkboard, .inkboard.json, .drawio, .excalidraw, .canvas, .mmd, .svg, .png, .pdf)");
            };
            // the formats that are diagrams have no place for a web address: said, never dropped in silence
            if matches!(ext.as_str(), "drawio" | "excalidraw" | "canvas" | "mmd" | "mermaid") {
                let pages = if ext == "drawio" { &doc.pages[..] } else { &doc.pages[idx..=idx] };
                let kept = pages.iter().flat_map(|p| p.objects.iter()).filter(|o| o.url.is_some()).count();
                if kept > 0 {
                    eprintln!("note: {kept} web address(es) are not kept by this format");
                }
            }
            inkboard_core::serial::write_atomic(&output, text.as_bytes()).with_context(|| format!("writing {}", output.display()))?;
            println!("{} → {}{}", input.display(), output.display(), if report.is_empty() { String::new() } else { format!("  (note: {report})") });
            Ok(())
        }
    }
}

/// Ends the process with the code a `check` or a `diff` gives: the result, or 2 and a message when a file could not be read.
fn finish(result: Result<i32>) -> ! {
    match result {
        Ok(code) => std::process::exit(code),
        Err(e) => {
            eprintln!("error: {e:#}");
            std::process::exit(2)
        }
    }
}

/// Reads a board for `check` or `diff`: what the import could not keep goes to the error output, so that the result on the standard output
/// stays what a script expects.
fn read_reported(path: &Path) -> Result<Document> {
    let (doc, report) = read(path)?;
    if !report.is_empty() {
        eprintln!("note: {}: {report}", path.display());
    }
    Ok(doc)
}

fn run_check(input: &Path, json: bool) -> Result<i32> {
    let doc = read_reported(input)?;
    let pages: Vec<_> = doc.pages.iter().map(|p| (p, inkboard_core::layout_check::check(p, &inkboard_core::layout_check::Options::default()))).collect();
    let any = pages.iter().any(|(_, r)| !r.issues.is_empty());
    println!("{}", if json { inkboard_core::diff::check_json(&pages) } else { inkboard_core::diff::check_text(&pages).trim_end().to_owned() });
    Ok(i32::from(any))
}

fn run_diff(before: &Path, after: &Path, json: bool) -> Result<i32> {
    for path in [before, after] {
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
        let content = std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
        if inkboard_formats::detect(name, &content) != Some(inkboard_formats::Format::Native) {
            bail!("{name} is not a native board (.inkboard): other formats do not keep the identifiers that ink diff compares by");
        }
    }
    let (a, b) = (read_reported(before)?, read_reported(after)?);
    let d = inkboard_core::diff::diff(&a, &b);
    println!("{}", if json { inkboard_core::diff::to_json(&d) } else { inkboard_core::diff::to_text(&d).trim_end().to_owned() });
    Ok(i32::from(!d.is_empty()))
}

/// Synthetic board: ~60 % labelled shapes, ~25 % strokes, ~15 % bound connectors.
fn bench_document(count: usize) -> Document {
    use inkboard_core::{Align, BoxGeom, Connector, Document, End, Frame, Id, Kind, Label, Object, Pt, Style, style};
    let mut seed = 0x2545_F491_4F6C_DD1Du64;
    let mut rnd = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        f64::from(u16::try_from(seed % 10_000).expect("below 10 000")) / 10_000.0
    };
    let mut doc = Document::new("Bench");
    let cols = num::to_usize(num::f64_of(count).sqrt().ceil());
    let mut shapes: Vec<Id> = Vec::new();
    let mut objs: Vec<Object> = Vec::new();
    for i in 0..count {
        let (cx, cy) = (num::f64_of(i % cols) * 260.0, num::f64_of(i / cols) * 200.0);
        let kind = rnd();
        if kind < 0.60 {
            let geom = [BoxGeom::Rect, BoxGeom::Ellipse, BoxGeom::Diamond, BoxGeom::Sticky][num::to_usize(rnd() * 4.0) % 4];
            let o = Object::new_box(
                geom,
                Frame::new(cx, cy, 160.0, 90.0),
                Style { fill: Some(style::FILLS[num::to_usize(rnd() * 10.0) % 10]), ..Style::default() },
                Label::new(&format!("Node {i}"), 20.0, Align::Center),
            );
            shapes.push(o.id.clone());
            objs.push(o);
        } else if kind < 0.85 {
            let mut p = Pt::new(cx, cy + 100.0);
            let pts: Vec<Pt> = (0..30)
                .map(|_| {
                    p = Pt::new(p.x + rnd() * 8.0, p.y + (rnd() - 0.5) * 10.0);
                    p
                })
                .collect();
            objs.push(Object::new_pen(pts, false, Style::default()));
        } else if shapes.len() > 2 {
            let a = shapes[shapes.len() - 1].clone();
            // local links, like in a real diagram: to one of the 8 previous shapes
            let b = shapes[shapes.len().saturating_sub(2 + num::to_usize(rnd() * 8.0)) % shapes.len()].clone();
            if a != b {
                objs.push(Object::new(Kind::Connector(Connector::new(End::bound(a), End::bound(b))), Style { width: 2.0, ..Style::default() }));
            }
        }
    }
    doc.pages[0].objects = objs;
    doc
}
