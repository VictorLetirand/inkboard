//! Deep zoom: the geometry of a linked object that shows the page it leads to inside itself, and of the hand-over from the page to that
//! page without a jump of the picture. Pure functions: nothing here draws or knows a window.
//!
//! The linked page is fitted in the rectangle of the object (centered, margin included, never stretched); a point of the page then has a place
//! in the page of the object, and the view of the linked page that shows the same picture follows from the view of the object's page.

use eframe::egui;
use inkboard_core::{Frame, Id, Pt, Rect, View};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};

/// Share of the smaller side of an object kept free around the linked page, on each side.
const MARGIN_SHARE: f64 = 0.1;
/// Most that margin takes on a side, in the units of the page of the object (the 70 points of "Fit all").
const MARGIN_MAX: f64 = 70.0;
/// Bounds of the fit, as the ones of "Fit all".
const SCALE_MIN: f64 = 1e-9;
const SCALE_MAX: f64 = 2.0;

/// How a linked page sits inside the object that leads to it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Link {
    /// The object, in its page.
    pub frame: Frame,
    /// The middle of what the linked page holds, in the units of the linked page.
    pub center: Pt,
    /// Units of the object's page for one unit of the linked page.
    pub scale: f64,
}

impl Link {
    /// Fits `content` (what the linked page holds; `None` for an empty page) in `frame`.
    #[must_use]
    pub fn new(frame: Frame, content: Option<Rect>) -> Self {
        let (mw, mh) = ((MARGIN_SHARE * frame.w).min(MARGIN_MAX), (MARGIN_SHARE * frame.h).min(MARGIN_MAX));
        let (inside_w, inside_h) = ((frame.w - 2.0 * mw).max(1.0), (frame.h - 2.0 * mh).max(1.0));
        let Some(c) = content.filter(|c| c.w.is_finite() && c.h.is_finite() && c.x.is_finite() && c.y.is_finite()) else {
            return Self { frame, center: Pt::new(0.0, 0.0), scale: 1.0 };
        };
        // the same bounds as "Fit all": a page that is one point or one line is not stretched without end
        let scale = (inside_w / c.w.max(1e-9)).min(inside_h / c.h.max(1e-9)).clamp(SCALE_MIN, SCALE_MAX);
        Self { frame, center: Pt::new(c.x + c.w / 2.0, c.y + c.h / 2.0), scale }
    }

    /// The place in the page of the object of a point of the linked page.
    #[must_use]
    pub fn outer_point(&self, q: Pt) -> Pt {
        self.frame.to_world(Pt::new(self.scale * (q.x - self.center.x), self.scale * (q.y - self.center.y)))
    }

    /// The point of the linked page at a place of the page of the object.
    #[must_use]
    pub fn inner_point(&self, p: Pt) -> Pt {
        let l = self.frame.to_local(p);
        Pt::new(self.center.x + l.x / self.scale, self.center.y + l.y / self.scale)
    }

    /// Is the object not turned (or turned by whole turns)?
    fn upright(&self) -> bool {
        is_upright(&self.frame)
    }

    /// The view of the linked page that shows what the view of the page of the object shows, point for point. `None` when the object is
    /// turned: a view has no rotation, so no view of the linked page can match.
    #[must_use]
    pub fn view_inside(&self, outer: View) -> Option<View> {
        if !self.upright() {
            return None;
        }
        let c = self.frame.center();
        Some(View {
            x: outer.x + outer.zoom * (c.x - self.scale * self.center.x),
            y: outer.y + outer.zoom * (c.y - self.scale * self.center.y),
            zoom: outer.zoom * self.scale,
        })
    }

    /// Inverse of [`Link::view_inside`].
    #[must_use]
    pub fn view_outside(&self, inner: View) -> Option<View> {
        if !self.upright() {
            return None;
        }
        let (c, zoom) = (self.frame.center(), inner.zoom / self.scale);
        Some(View { x: inner.x - zoom * (c.x - self.scale * self.center.x), y: inner.y - zoom * (c.y - self.scale * self.center.y), zoom })
    }
}

/// An object covers this share of the window to show its page, and keeps showing it down to the second one.
const SHOW_COVER: f32 = 0.25;
const HIDE_COVER: f32 = 0.18;
/// Or an object as wide as this share of the window with at least this share of the window visible, and the same to keep showing it.
const WIDE_SHOW: f32 = 0.6;
const WIDE_SHOW_COVER: f32 = 0.10;
const WIDE_KEEP: f32 = 0.45;
const WIDE_KEEP_COVER: f32 = 0.06;
/// Narrowest object (screen points) that shows its page, and the width it keeps showing it down to.
const MIN_WIDTH: f32 = 160.0;
const KEEP_WIDTH: f32 = 128.0;
/// Time the preview takes to appear.
const FADE_SECS: f64 = 0.15;
/// How many pages are drawn inside one another: the linked page, and what its own linked objects show.
pub const MAX_DEPTH: usize = 2;

/// Is the object not turned (or turned by whole turns)? Only such an object can show a page that a view can match.
#[must_use]
pub fn is_upright(frame: &Frame) -> bool {
    let a = frame.angle.rem_euclid(std::f64::consts::TAU);
    a < 1e-9 || std::f64::consts::TAU - a < 1e-9
}

/// Whether a linked object shows its page: it covers enough of the window and is wide enough on the screen, with a margin before it stops.
#[must_use]
pub fn wants_preview(object: egui::Rect, window: egui::Rect, shown: bool) -> bool {
    let area = window.area();
    if area <= 0.0 || !object.is_finite() || !object.intersects(window) {
        return false;
    }
    let cover = object.intersect(window).area() / area;
    // an object that hangs out of the window (the box of a corner one zooms into) shows its page once it is wide enough, with less visible
    let (wide, wide_cover) = if shown { (WIDE_KEEP, WIDE_KEEP_COVER) } else { (WIDE_SHOW, WIDE_SHOW_COVER) };
    let by_share = if shown { cover >= HIDE_COVER && object.width() >= KEEP_WIDTH } else { cover >= SHOW_COVER && object.width() >= MIN_WIDTH };
    by_share || (object.width() >= wide * window.width() && cover >= wide_cover)
}

/// Which linked objects show their page right now, and since when (for the fade and for the margin of the decision).
#[derive(Default)]
pub struct Previews {
    since: HashMap<Id, f64>,
    seen: HashSet<Id>,
    animating: bool,
    /// What a page that is shown needs to be drawn quickly, kept while it is shown and the document has not changed.
    pages: HashMap<Id, (u64, std::rc::Rc<PageCache>)>,
    pages_seen: HashSet<Id>,
}

/// The lookup table and the spatial index of a page shown inside an object, and what it holds (to fit it).
pub struct PageCache {
    pub ids: HashMap<Id, usize>,
    pub index: Option<inkboard_core::spatial::SpatialIndex>,
    pub content: Option<Rect>,
}

impl Previews {
    /// Decides for one object during a frame: how opaque its preview is (`None`: no preview).
    /// Inside another preview (`nested`) the window share cannot be asked of an object that is already small: only its width counts.
    pub fn decide(&mut self, id: &Id, object: egui::Rect, window: egui::Rect, now: f64, nested: bool) -> Option<f32> {
        let shown = self.since.contains_key(id);
        let wanted = if nested {
            object.is_finite() && object.width() >= if shown { KEEP_WIDTH } else { MIN_WIDTH } && object.intersects(window)
        } else {
            wants_preview(object, window, shown)
        };
        if !wanted {
            self.since.remove(id);
            return None;
        }
        let since = *self.since.entry(id.clone()).or_insert(now);
        self.seen.insert(id.clone());
        let k = ((now - since) / FADE_SECS).clamp(0.0, 1.0);
        self.animating |= k < 1.0;
        Some(inkboard_core::num::f32(k))
    }

    /// The tables of a page that is shown, rebuilt when the document changed (`revision`).
    pub fn page_cache(&mut self, page: &inkboard_core::Page, revision: u64) -> std::rc::Rc<PageCache> {
        self.pages_seen.insert(page.id.clone());
        if let Some((rev, cache)) = self.pages.get(&page.id)
            && *rev == revision
        {
            return cache.clone();
        }
        let ids = inkboard_core::spatial::id_index(page);
        let index = (page.objects.len() >= crate::app::INDEX_MIN_OBJECTS).then(|| inkboard_core::spatial::SpatialIndex::build(page, &ids));
        let cache = std::rc::Rc::new(PageCache { ids, index, content: page.content_bounds() });
        self.pages.insert(page.id.clone(), (revision, cache.clone()));
        cache
    }

    /// Ends a frame: what was not visited is forgotten. True while a preview is still fading in (another frame is needed).
    pub fn end_frame(&mut self) -> bool {
        let seen = std::mem::take(&mut self.seen);
        self.since.retain(|id, _| seen.contains(id));
        let pages = std::mem::take(&mut self.pages_seen);
        self.pages.retain(|id, _| pages.contains(id));
        std::mem::take(&mut self.animating)
    }

    /// The objects that show their page.
    #[must_use]
    pub fn shown(&self) -> Vec<Id> {
        self.since.keys().cloned().collect()
    }
}

/// What the drawing of a page needs to draw the previews of its linked objects.
pub struct Deep<'a> {
    pub window: egui::Rect,
    pub now: f64,
    pub state: &'a RefCell<Previews>,
    /// The revision of the document: what was kept about a page is valid while it is the same.
    pub revision: u64,
    /// The pages being drawn, from the outermost: a link to one of them is drawn as an ordinary object.
    pub stack: Vec<Id>,
}
#[cfg(test)]
mod tests {
    use super::*;

    fn near(a: Pt, b: Pt) -> bool {
        (a.x - b.x).abs() < 1e-6 && (a.y - b.y).abs() < 1e-6
    }

    fn screen(v: View, p: Pt) -> Pt {
        Pt::new(v.x + v.zoom * p.x, v.y + v.zoom * p.y)
    }

    /// Objects of several proportions, turned or not, and pages of several shapes (and an empty one).
    fn cases() -> Vec<Link> {
        let mut all = Vec::new();
        for (w, h) in [(400.0, 300.0), (100.0, 900.0), (900.0, 40.0), (50.0, 50.0)] {
            for angle in [0.0, 0.7, -2.1] {
                for content in [Some(Rect::new(-300.0, 20.0, 1000.0, 400.0)), Some(Rect::new(5.0, 5.0, 10.0, 600.0)), Some(Rect::new(0.0, 0.0, 0.0, 0.0)), None]
                {
                    let mut frame = Frame::new(130.0, -70.0, w, h);
                    frame.angle = angle;
                    all.push(Link::new(frame, content));
                }
            }
        }
        all
    }

    #[test]
    fn a_point_goes_to_the_page_of_the_object_and_comes_back() {
        for link in cases() {
            for q in [Pt::new(0.0, 0.0), Pt::new(-123.5, 987.25), Pt::new(1e5, -3e4)] {
                let back = link.inner_point(link.outer_point(q));
                assert!(near(back, q) || (back.x - q.x).abs() < 1e-6 * (1.0 + q.x.abs()), "{link:?}: {q:?} came back as {back:?}");
            }
        }
    }

    #[test]
    fn the_linked_page_is_fitted_in_the_object_without_stretching_and_the_middle_of_its_content_is_the_middle_of_the_object() {
        let link = Link::new(Frame::new(0.0, 0.0, 400.0, 300.0), Some(Rect::new(100.0, 200.0, 1000.0, 200.0)));
        assert!(near(link.outer_point(Pt::new(600.0, 300.0)), Pt::new(200.0, 150.0)), "{:?}", link.outer_point(Pt::new(600.0, 300.0)));
        // 1000 wide in a 400 wide object with a margin of 40 on each side
        assert!((link.scale - 0.32).abs() < 1e-9, "{}", link.scale);
        // the width is the limit: the height is a third of the object's, and a point at the edge of the content stays inside the object
        let left = link.outer_point(Pt::new(100.0, 300.0));
        assert!((left.x - 40.0).abs() < 1e-9, "{left:?}");
    }

    #[test]
    fn an_empty_or_degenerate_page_gives_a_finite_fit() {
        for content in [None, Some(Rect::new(3.0, 4.0, 0.0, 0.0)), Some(Rect::new(0.0, 0.0, 1e12, 1.0)), Some(Rect::new(1e15, 1e15, 2.0, 2.0))] {
            let link = Link::new(Frame::new(0.0, 0.0, 200.0, 100.0), content);
            assert!(link.scale.is_finite() && link.scale > 0.0, "{content:?}: {}", link.scale);
            let p = link.outer_point(Pt::new(1.0, 1.0));
            assert!(p.x.is_finite() && p.y.is_finite(), "{content:?}: {p:?}");
        }
    }

    #[test]
    fn the_view_inside_shows_the_same_picture_and_goes_back_exactly() {
        for link in cases().into_iter().filter(|l| l.frame.angle == 0.0) {
            for outer in [View { x: 0.0, y: 0.0, zoom: 1.0 }, View { x: -4321.5, y: 877.25, zoom: 7.3 }, View { x: 12.0, y: 9.0, zoom: 0.05 }] {
                let inner = link.view_inside(outer).expect("an object that is not turned");
                for q in [Pt::new(0.0, 0.0), Pt::new(-300.0, 20.0), Pt::new(700.0, 420.0)] {
                    let (a, b) = (screen(outer, link.outer_point(q)), screen(inner, q));
                    assert!(
                        (a.x - b.x).abs() < 1e-6 * (1.0 + a.x.abs()) && (a.y - b.y).abs() < 1e-6 * (1.0 + a.y.abs()),
                        "{link:?} {outer:?}: {a:?} against {b:?}"
                    );
                }
                let again = link.view_outside(inner).expect("not turned");
                assert!(
                    (again.x - outer.x).abs() < 1e-6 * (1.0 + outer.x.abs()) && (again.y - outer.y).abs() < 1e-6 * (1.0 + outer.y.abs()),
                    "{again:?} against {outer:?}"
                );
                assert!((again.zoom - outer.zoom).abs() < 1e-9 * outer.zoom, "{again:?} against {outer:?}");
            }
        }
    }

    #[test]
    fn a_turned_object_has_no_matching_view() {
        let mut frame = Frame::new(0.0, 0.0, 200.0, 100.0);
        frame.angle = 0.3;
        let link = Link::new(frame, Some(Rect::new(0.0, 0.0, 10.0, 10.0)));
        assert!(link.view_inside(View::default()).is_none());
        assert!(link.view_outside(View::default()).is_none());
        // a whole turn is no turn
        frame.angle = std::f64::consts::TAU;
        assert!(Link::new(frame, None).view_inside(View::default()).is_some());
    }
}
