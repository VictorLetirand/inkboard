//! `inkboard-core`: the whiteboard engine, with no UI dependency.
//!
//! - [`model`]: documents, pages, layers, objects.
//! - [`connector`]: arrows bound to objects, recomputed on demand.
//! - [`hit`]: bounding boxes and selection.
//! - [`history`] / [`editor`]: undoable modifications.
//! - [`svg`]: SVG export; [`layout`]: automatic graph layout.
//! - [`num`]: lossy numeric conversions with a documented behaviour.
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

pub mod connector;
pub mod diff;
pub mod editor;
pub mod geom;
pub mod highlight;
pub mod history;
pub mod hit;
pub mod layout;
pub mod layout_check;
pub mod model;
pub mod num;
pub mod pen;
pub mod restore;
pub mod route;
pub mod search;
pub mod serial;
pub mod spatial;
pub mod style;
pub mod svg;
pub mod svgcolor;
pub mod text;
pub mod transform;
pub mod weburl;

pub use connector::{Anchor, Arrowhead, AttachSide, Connector, End, HeadExt, HeadPart, Route, head_glyph};
pub use editor::Editor;
pub use geom::{Frame, Pt, Rect};
pub use model::{
    Asset, AssetId, Background, BgPreset, BoxGeom, BoxObj, Document, Id, ImageObj, Kind, Label, Layer, Object, Page, Pattern, PenObj, Table, VAlign, View,
};
pub use style::{Align, Color, Dash, FontFamily, Style};
pub use text::{ApproxMeasurer, Format, Measurer, RichText, Span, SpanStyle};

/// Property tests of the features added last: the search, the purge of restore points, and the page links in files.
#[cfg(test)]
mod robustness {
    use super::*;
    use crate::restore::{self, Kind as PointKind};
    use proptest::prelude::*;
    use std::path::PathBuf;

    fn boxed(id: String, text: &str) -> Object {
        let label = Label { text: RichText::plain(text), ..Label::default() };
        let mut o = Object::new_box(BoxGeom::Rect, Frame::new(0.0, 0.0, 10.0, 10.0), Style::default(), label);
        o.id = Id(id);
        o
    }

    fn lower(text: &str) -> String {
        text.to_lowercase()
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(256))]

        /// Whatever the query and the texts (any Unicode, case mappings that change the length, huge strings), the search does not panic;
        /// everything it finds contains the query, everything it skips does not, and each object comes once.
        #[test]
        fn the_search_never_panics_and_is_exact(texts in proptest::collection::vec(any::<String>(), 0..12), query in any::<String>(), big in 0usize..3) {
            let mut doc = Document::new("p");
            let mut texts = texts;
            if big > 0 {
                texts.push(query.repeat(big * 500));
            }
            doc.pages[0].objects = texts.iter().enumerate().map(|(i, t)| boxed(format!("o{i}"), t)).collect();
            let hits = search::find(&doc, &query);
            if query.is_empty() {
                prop_assert!(hits.is_empty());
            }
            let mut seen = std::collections::HashSet::new();
            for h in &hits {
                prop_assert!(seen.insert(h.object.clone()), "an object twice");
                let index: usize = h.object.0[1..].parse().unwrap();
                prop_assert!(lower(&texts[index]).contains(&lower(&query)));
            }
            if !query.is_empty() {
                for (i, t) in texts.iter().enumerate() {
                    let found = hits.iter().any(|h| h.object.0 == format!("o{i}"));
                    prop_assert_eq!(found, lower(t).contains(&lower(&query)), "object {}", i);
                }
            }
        }
    }

    struct Dir(PathBuf);
    impl Drop for Dir {
        fn drop(&mut self) {
            std::fs::remove_dir_all(&self.0).ok();
        }
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(24))]

        /// Any sequence of creations, each sparing a point that was kept earlier: the new point and the spared one always survive, no
        /// file that is not a restore point is ever deleted, and no more than 20 points of a kind remain.
        #[test]
        fn the_purge_never_removes_a_spared_point_or_a_foreign_file(steps in proptest::collection::vec((any::<bool>(), 0u64..40, any::<prop::sample::Index>()), 1..70)) {
            let dir = Dir(std::env::temp_dir().join(format!("inkboard-prop-{}", Id::new())));
            std::fs::create_dir_all(dir.0.join("k")).unwrap();
            let foreign = ["notes.txt", "manual-notes.inkboard.json", "auto-1.inkboard.json", "manual-000000000099-000.inkboard.tmp-save"];
            for name in foreign {
                std::fs::write(dir.0.join("k").join(name), "keep me").unwrap();
            }
            let doc = Document::new("a");
            let mut spare: Option<restore::Point> = None;
            for (manual, time, pick) in steps {
                let kind = if manual { PointKind::Manual } else { PointKind::Auto };
                let existing = restore::points(&dir.0, "k").unwrap();
                spare = if existing.is_empty() { None } else { Some(existing[pick.index(existing.len())].clone()) };
                let point = restore::create_sparing(&dir.0, "k", &doc, kind, time, spare.as_ref()).unwrap();
                prop_assert!(point.path.exists(), "the new point was purged");
                if let Some(s) = &spare {
                    prop_assert!(s.path.exists(), "the spared point was purged");
                }
                for name in foreign {
                    prop_assert!(dir.0.join("k").join(name).exists(), "{} was deleted", name);
                }
                let all = restore::points(&dir.0, "k").unwrap();
                for k in [PointKind::Manual, PointKind::Auto] {
                    prop_assert!(all.iter().filter(|p| p.kind == k).count() <= restore::KEEP);
                }
            }
            let _ = &spare;
        }
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(128))]

        /// A document whose objects link to pages that exist, or not, or to any text, comes back identical from its file, and the file is
        /// version 4 exactly when some object has a link.
        #[test]
        fn a_document_with_links_survives_its_file(links in proptest::collection::vec(proptest::option::of("[a-zA-Z0-9 _-]{1,40}"), 0..10), pages in 1usize..4) {
            let mut doc = Document::new("links");
            for n in 1..pages {
                doc.pages.push(Page::new(&format!("Page {n}")));
            }
            let real = doc.pages.last().unwrap().id.clone();
            for (i, link) in links.iter().enumerate() {
                let mut o = boxed(format!("o{i}"), "text");
                o.link = link.as_ref().map(|l| if l.starts_with('a') { real.clone() } else { Id(l.clone()) });
                doc.pages[0].objects.push(o);
            }
            let back = serial::from_json(&serial::to_json(&doc, false)).unwrap();
            prop_assert_eq!(&back, &doc);
            let any_link = links.iter().any(Option::is_some);
            prop_assert_eq!(serial::required_version(&doc) == 4, any_link);
            prop_assert_eq!(serial::to_json(&doc, false).contains(r#""link":"#), any_link);
        }
    }
}
