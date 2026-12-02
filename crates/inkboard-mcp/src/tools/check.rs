//! `check_layout`: the measurable defects of a page, as a list of issues with object ids (see `inkboard_core::layout_check` for the rules).

use super::{Res, edit, obj, page_prop, path_prop};
use inkboard_core::layout_check::{DEFAULT_EXPORT_WIDTH, Issue, Options, Severity, check};
use inkboard_core::{Editor, Id};
use serde_json::{Value, json};

/// Tools exposed by this module.
pub(super) const NAMES: &[&str] = &["check_layout"];
/// Those that do not modify the board.
pub(super) const READ_ONLY: &[&str] = &["check_layout"];

const EXPORT_WIDTH_MIN: f64 = 100.0;
const EXPORT_WIDTH_MAX: f64 = 20000.0;

/// Schemas for `tools/list`.
pub(super) fn specs() -> Vec<Value> {
    vec![json!({"name": "check_layout",
        "description": "Lists the measurable layout defects of a page, with the ids of the objects involved, so you can fix them without guessing from a picture. Read-only. \
            Returns {ok, issues: [{kind, severity, ids, message, ...details}], metrics: {objects, connectors, content_box, aspect, min_text_px, empty_cells, coverage, frame_top_offset}}; `ok` is true when there is no issue (errors and warnings). \
            Errors: overlap, text_overflow, word_split, connector_through_object, unbound_connector, duplicate_connector. \
            Warnings: text_outside_frame, connector_crossing, shared_segment, label_collision, small_text, unbalanced (reason aspect, empty_region, staircase or coverage), sparse_frame, broken_link (an object's page link leads to a deleted page), link_loop (page links lead back to this page). \
            `ids` keeps only the issues that involve one of these objects (page-level `unbalanced` is then left out). `export_width` (pixels, default 1600) is the width the page will be exported at, used for `small_text` and `min_text_px`. \
            Text is measured approximately and objects are compared by their bounding boxes, so a few reports can be false alarms (look at them with `render`). Run it after drawing, fix the errors, run it again.",
        "inputSchema": obj(json!({
            "path": path_prop(),
            "page": page_prop(),
            "ids": {"type": "array", "items": {"type": "string"}, "minItems": 1, "description": "Only report the issues that involve these objects."},
            "export_width": {"type": "number", "minimum": EXPORT_WIDTH_MIN, "maximum": EXPORT_WIDTH_MAX, "description": "Width in pixels of the planned export (default 1600), for the text-size checks."}
        }), &[])})]
}

/// Runs the tool when this module owns it, `None` otherwise.
pub(super) fn apply(ed: &mut Editor, name: &str, a: &Value) -> Option<Res<Value>> {
    (name == "check_layout").then(|| check_layout(ed, a))
}

/// Page links of the current page that lead nowhere (`broken_link`: the page was deleted) or round in a circle (`link_loop`: the
/// target page leads back, through other links, to this page). Needs the whole document, so it is not part of the page check.
fn link_issues(ed: &Editor, only: Option<&[Id]>) -> Vec<Issue> {
    let pages = &ed.doc.pages;
    let name_of = |id: &Id| pages.iter().position(|p| &p.id == id).map(|i| format!("{} \"{}\"", i + 1, pages[i].name));
    // Can `from` reach `goal` by following links (pages already seen are not entered twice)?
    let reaches = |from: &Id, goal: &Id| {
        let (mut seen, mut todo) = (vec![from.clone()], vec![from.clone()]);
        while let Some(at) = todo.pop() {
            if &at == goal {
                return true;
            }
            for next in pages.iter().filter(|p| p.id == at).flat_map(|p| p.objects.iter()).filter_map(|o| o.link.as_ref()) {
                if !seen.contains(next) {
                    seen.push(next.clone());
                    todo.push(next.clone());
                }
            }
        }
        false
    };
    let mut out = Vec::new();
    for o in &ed.page().objects {
        let Some(target) = o.link.as_ref() else { continue };
        if only.is_some_and(|ids| !ids.contains(&o.id)) {
            continue;
        }
        let issue = |kind: &'static str, message: String| Issue { kind, severity: Severity::Warning, ids: vec![o.id.clone()], message, details: Vec::new() };
        match name_of(target) {
            None => {
                out.push(issue("broken_link", "the page this object leads to was deleted: link it to another page or remove the link (point_to_page)".into()));
            }
            Some(name) if reaches(target, &ed.current) => {
                out.push(issue(
                    "link_loop",
                    format!("the link to page {name} leads back to this page through other links: zooming in would go round in circles"),
                ));
            }
            Some(_) => {}
        }
    }
    out
}

fn check_layout(ed: &mut Editor, a: &Value) -> Res<Value> {
    let export_width = edit::num_arg(a, "export_width", EXPORT_WIDTH_MIN, EXPORT_WIDTH_MAX)?.unwrap_or(DEFAULT_EXPORT_WIDTH);
    let ids: Option<Vec<Id>> = match a.get("ids") {
        None | Some(Value::Null) => None,
        Some(_) => Some(edit::ids_arg(ed, a, "ids")?),
    };
    let mut report = check(ed.page(), &Options { export_width, ids: ids.as_deref() });
    report.issues.extend(link_issues(ed, ids.as_deref()));
    let issues: Vec<Value> = report
        .issues
        .iter()
        .map(|i| {
            let mut v = json!({"kind": i.kind, "severity": i.severity.name(), "ids": i.ids.iter().map(|id| &id.0).collect::<Vec<_>>(), "message": i.message});
            for (k, d) in &i.details {
                v[*k] = d.clone();
            }
            v
        })
        .collect();
    let m = &report.metrics;
    let round = |v: f64| (v * 100.0).round() / 100.0;
    let mut out = json!({
        "ok": report.ok(),
        "issues": issues,
        "metrics": {
            "objects": m.objects,
            "connectors": m.connectors,
            "content_box": m.content_box.map(|r| json!({"x": round(r.x), "y": round(r.y), "w": round(r.w), "h": round(r.h)})),
            "aspect": m.aspect.map(round),
            "min_text_px": m.min_text_px.map(round),
            "empty_cells": m.empty_cells,
            "coverage": m.coverage.map(round),
            "frame_top_offset": round(m.frame_top_offset),
            "export_width": export_width,
        }
    });
    if report.truncated {
        out["truncated"] = json!(format!("only the first {} issues of each kind are listed", inkboard_core::layout_check::MAX_PER_KIND));
    }
    Ok(out)
}
