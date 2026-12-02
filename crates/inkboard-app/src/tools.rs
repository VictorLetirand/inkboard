//! Canvas interactions: tools, selection, handles, text editing.

/// Distance, in screen points, the pointer must go from where it was pressed before a press on an arrow handle is a drag.
const CLICK_SLOP: f64 = 3.0;

use crate::app::App;
use crate::i18n::t;
use crate::render::{Cam, Renderer};
use eframe::egui::{self, Color32, CursorIcon, PointerButton, Pos2, Sense, Shape, Stroke, vec2};
use inkboard_core::connector::{landmarks, pick_anchor};
use inkboard_core::geom::{Frame, Pt, Rect};
use inkboard_core::num;
use inkboard_core::transform::{Handle, constrain_angle, resize_frame, resize_rect, rotation_toward, scale_objects, snap_angle, snap_point};
use inkboard_core::{Align, Anchor, Arrowhead, BoxGeom, Connector, Dash, End, Id, ImageObj, Kind, Label, Object, Page, PenObj, Style, Table, View, style};
use std::collections::HashSet;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    Select,
    Hand,
    Pen,
    Highlighter,
    Eraser,
    Shape(BoxGeom),
    Line,
    Arrow,
    Text,
    Sticky,
    Table,
    /// Vote dots: one click drops a dot.
    Vote,
    /// Laser pointer: a fading red trail, to point without drawing.
    Laser,
}

pub use crate::rich_edit::Editing;

pub enum Drag {
    Pan {
        from: Pos2,
        view: View,
    },
    Move {
        start: Pt,
        orig: Vec<Object>,
        moved: bool,
        collapse_to: Option<Id>,
    },
    Resize {
        handle: Handle,
        orig: Vec<Object>,
        orig_frame: Frame,
        orig_rect: Rect,
        single_frame: bool,
    },
    Rotate {
        center: Pt,
        a0: f64,
        orig: Vec<Object>,
    },
    Endpoint {
        orig: Object,
        is_start: bool,
        /// Where the handle was pressed (world), and whether the pointer has gone further than `CLICK_SLOP` from it since: a click that
        /// does not move changes nothing.
        from: Pt,
        moved: bool,
    },
    /// Waypoint of a connector; `inserted`: the point has just been created from a segment-midpoint handle.
    Via {
        orig: Object,
        idx: usize,
        inserted: bool,
    },
    Marquee {
        start: Pt,
        base: Vec<Id>,
    },
    Draw {
        pts: Vec<Pt>,
        pressures: Vec<f32>,
        has_force: bool,
    },
    Create {
        tool: Tool,
        start: Pt,
        start_target: Option<Id>,
        /// Anchor read where the pointer was pressed, not on the grid point `start` is snapped to.
        start_anchor: Anchor,
    },
    Erase {
        hit: Vec<Id>,
        last: Pt,
    },
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum HandleKind {
    Resize(Handle),
    Rotate,
    Start,
    End,
    Via(usize),
    Mid(usize),
}

struct SelBox {
    frame: Frame,
    edges: bool,
    rotate: bool,
    /// A single object with a frame (shape, image, table): exact resizing in its own frame of reference.
    single_frame: bool,
    ends: Option<(Pt, Pt)>,
    /// Waypoints (single connector only).
    via: Vec<Pt>,
}

const MIN_SIZE: f64 = 4.0;

impl App {
    /// Start of a "live" modification (panel slider): remembers the original state.
    pub fn live_apply(&mut self, f: &dyn Fn(&mut Object)) {
        if self.prop_edit.is_none() {
            self.prop_edit = Some(self.editable_selection());
        }
        let mut objs = self.prop_edit.clone().unwrap_or_default();
        objs.iter_mut().for_each(f);
        self.set_live(&objs);
    }

    /// End of the live modification: a single undo step.
    pub fn live_end(&mut self) {
        if let Some(orig) = self.prop_edit.take() {
            self.commit_live(&orig);
        }
    }

    fn page_mut(&mut self) -> &mut Page {
        let id = self.ed.current.clone();
        let idx = self.ed.doc.pages.iter().position(|p| p.id == id).unwrap_or(0);
        &mut self.ed.doc.pages[idx]
    }

    /// Applies objects to the page without touching the history (preview during a gesture).
    pub(crate) fn set_live(&mut self, objs: &[Object]) {
        let page = self.page_mut();
        for o in objs {
            if let Some(i) = page.index_of(&o.id) {
                page.objects[i] = o.clone();
            }
        }
    }

    /// Ends a gesture: the history receives a single "before / after".
    fn commit_live(&mut self, orig: &[Object]) {
        let finals: Vec<Object> = orig.iter().filter_map(|o| self.ed.page().get(&o.id).cloned()).collect();
        self.set_live(orig);
        self.ed.transact(|e| {
            for f in finals {
                e.replace(f);
            }
        });
    }

    fn selected_objects(&self) -> Vec<Object> {
        self.ed.page().objects.iter().filter(|o| self.sel.contains(&o.id)).cloned().collect()
    }

    pub fn editable_selection(&self) -> Vec<Object> {
        let p = self.ed.page();
        p.objects.iter().filter(|o| self.sel.contains(&o.id) && !p.is_locked(o)).cloned().collect()
    }

    pub(crate) fn select_with_groups(&mut self, ids: &[Id]) {
        self.sel = self.ed.page().expand_groups(ids);
    }

    fn selection_box(&self) -> Option<SelBox> {
        let page = self.ed.page();
        let objs = self.selected_objects();
        if objs.is_empty() || self.editing.is_some() {
            return None;
        }
        if objs.iter().all(|o| page.is_locked(o)) {
            return None;
        }
        if let [o] = objs.as_slice() {
            return Some(match &o.kind {
                Kind::Box(b) => SelBox { frame: b.frame, edges: b.geom != BoxGeom::Text, rotate: true, single_frame: true, ends: None, via: Vec::new() },
                Kind::Image(i) => SelBox { frame: i.frame, edges: true, rotate: true, single_frame: true, ends: None, via: Vec::new() },
                Kind::Table(t) => SelBox { frame: Frame::from_rect(t.rect()), edges: true, rotate: false, single_frame: true, ends: None, via: Vec::new() },
                Kind::Pen(p) => SelBox {
                    frame: Frame::from_rect(Rect::from_points(p.pts.iter().copied()).unwrap_or_default()),
                    edges: true,
                    rotate: true,
                    single_frame: false,
                    ends: None,
                    via: Vec::new(),
                },
                Kind::Connector(c) => {
                    let path = page.connector_path(c)?;
                    SelBox {
                        frame: Frame::from_rect(page.bounds(o)),
                        edges: false,
                        rotate: false,
                        single_frame: false,
                        ends: Some((path[0], path[path.len() - 1])),
                        via: c.via.clone(),
                    }
                }
            });
        }
        let r = page.bounds_of(&self.sel)?;
        Some(SelBox { frame: Frame::from_rect(r), edges: true, rotate: true, single_frame: false, ends: None, via: Vec::new() })
    }

    fn handles(&self, cam: &Cam) -> Vec<(HandleKind, Pos2)> {
        let Some(sb) = self.selection_box() else { return Vec::new() };
        if let Some((a, b)) = sb.ends {
            let mut v = vec![(HandleKind::Start, cam.s(a)), (HandleKind::End, cam.s(b))];
            // waypoint handles, then the midpoint of each segment (to create a new one)
            let controls: Vec<Pt> = std::iter::once(a).chain(sb.via.iter().copied()).chain(std::iter::once(b)).collect();
            for (i, p) in sb.via.iter().enumerate() {
                v.push((HandleKind::Via(i), cam.s(*p)));
            }
            for (k, w) in controls.windows(2).enumerate() {
                if w[0].dist(w[1]) * f64::from(cam.zoom) > 30.0 {
                    v.push((HandleKind::Mid(k), cam.s(w[0].lerp(w[1], 0.5))));
                }
            }
            return v;
        }
        let f = sb.frame;
        let mut v: Vec<(HandleKind, Pos2)> =
            Handle::ALL.iter().filter(|h| sb.edges || h.is_corner()).map(|h| (HandleKind::Resize(*h), cam.s(f.to_world(h.local(f.w, f.h))))).collect();
        if sb.rotate {
            v.push((HandleKind::Rotate, cam.s(f.to_world(Pt::new(0.0, -f.h / 2.0 - 28.0 / f64::from(cam.zoom))))));
        }
        v
    }

    pub(crate) fn hit_handle(&self, cam: &Cam, p: Pos2) -> Option<HandleKind> {
        self.handles(cam).into_iter().filter(|(_, hp)| hp.distance(p) <= 10.0).min_by(|a, b| a.1.distance(p).total_cmp(&b.1.distance(p))).map(|h| h.0)
    }

    /* ----------------------------------------------- Gesture start */

    fn press_select(&mut self, cam: &Cam, screen: Pos2, w: Pt, (shift, alt, ctrl): (bool, bool, bool)) {
        if let Some(h) = self.hit_handle(cam, screen) {
            let orig = self.editable_selection();
            let Some(sb) = self.selection_box() else { return };
            match h {
                HandleKind::Rotate => {
                    let center = if sb.single_frame { sb.frame.center() } else { sb.frame.rect().center() };
                    self.drag = Some(Drag::Rotate { center, a0: rotation_toward(center, w), orig });
                }
                HandleKind::Resize(handle) => {
                    let orig_rect = self.ed.page().bounds_of(&self.sel).unwrap_or(sb.frame.rect());
                    self.drag = Some(Drag::Resize { handle, orig, orig_frame: sb.frame, orig_rect, single_frame: sb.single_frame });
                }
                HandleKind::Start | HandleKind::End => {
                    if let Some(o) = orig.into_iter().next() {
                        self.drag = Some(Drag::Endpoint { orig: o, is_start: h == HandleKind::Start, from: w, moved: false });
                    }
                }
                HandleKind::Via(i) => {
                    if let Some(o) = orig.into_iter().next() {
                        if alt {
                            // Alt + click: removes this waypoint
                            self.ed.update(&o.id, |x| {
                                if let Kind::Connector(c) = &mut x.kind
                                    && i < c.via.len()
                                {
                                    c.via.remove(i);
                                }
                            });
                        } else {
                            self.drag = Some(Drag::Via { orig: o, idx: i, inserted: false });
                        }
                    }
                }
                HandleKind::Mid(k) => {
                    if let Some(o) = orig.into_iter().next() {
                        self.drag = Some(Drag::Via { orig: o, idx: k, inserted: true });
                    }
                }
            }
            return;
        }
        let tol = 6.0 / f64::from(cam.zoom);
        if let Some(i) = self.pick_at(w, tol) {
            let o = self.ed.page().objects[i].clone();
            if shift {
                let ids = self.ed.page().expand_groups(std::slice::from_ref(&o.id));
                if self.sel.contains(&o.id) {
                    self.sel.retain(|s| !ids.contains(s));
                } else {
                    self.sel.extend(ids);
                }
                return;
            }
            let was = self.sel.contains(&o.id);
            if !was {
                self.select_with_groups(std::slice::from_ref(&o.id));
            }
            let mut orig = self.editable_selection();
            // a frame carries what is entirely inside it, seen as it is now; with Ctrl it moves alone
            if alt && !orig.is_empty() {
                let mut ids: Vec<Id> = orig.iter().map(|o| o.id.clone()).collect();
                if !ctrl {
                    ids = self.with_frame_contents(&ids, true);
                }
                self.sel = self.ed.duplicate(&ids, Pt::ZERO);
                orig = self.editable_selection();
            }
            // (a copy already holds its content, and the originals are under it: they must not be taken again)
            if !ctrl && !alt {
                let ids: Vec<Id> = orig.iter().map(|o| o.id.clone()).collect();
                let carried: HashSet<Id> = self.ed.page().frame_contents(&ids, false).into_iter().collect();
                orig.extend(self.ed.page().objects.iter().filter(|o| carried.contains(&o.id)).cloned());
            }
            self.drag = Some(Drag::Move { start: w, orig, moved: false, collapse_to: was.then_some(o.id) });
        } else {
            let base = if shift { self.sel.clone() } else { Vec::new() };
            self.sel.clone_from(&base);
            self.drag = Some(Drag::Marquee { start: w, base });
        }
    }

    fn press_tool(&mut self, cam: &Cam, screen: Pos2, w: Pt, shift: bool, alt: bool, ctrl: bool) {
        // the pen's eraser end erases, whatever the active tool (except the hand)
        let tool = if self.tool != Tool::Hand && (self.eraser_probe)() { Tool::Eraser } else { self.tool };
        match tool {
            Tool::Select => self.press_select(cam, screen, w, (shift, alt, ctrl)),
            Tool::Hand => self.drag = Some(Drag::Pan { from: screen, view: self.ed.page().view }),
            Tool::Pen | Tool::Highlighter => {
                self.drag = Some(Drag::Draw { pts: vec![w], pressures: vec![self.pen_force.unwrap_or(0.5)], has_force: self.pen_force.is_some() });
            }
            Tool::Vote => self.insert_vote_dot(w),
            Tool::Laser => {}
            Tool::Eraser => {
                self.drag = Some(Drag::Erase { hit: Vec::new(), last: w });
                self.erase_at(w, w, f64::from(cam.zoom));
            }
            Tool::Text | Tool::Sticky | Tool::Shape(_) | Tool::Line | Tool::Arrow | Tool::Table => {
                let start = if self.snap { snap_point(w, f64::from(crate::render::GRID)) } else { w };
                let target = matches!(tool, Tool::Line | Tool::Arrow).then(|| self.ed.page().attach_target(w, 4.0 / f64::from(cam.zoom), &[])).flatten();
                let wpp = 1.0 / f64::from(cam.zoom);
                let start_anchor = target.as_ref().and_then(|id| self.ed.page().get(id)).map_or(Anchor::Auto, |o| pick_anchor(o, w, wpp));
                self.drag = Some(Drag::Create { tool, start, start_target: target, start_anchor });
            }
        }
    }

    fn erase_at(&mut self, a: Pt, b: Pt, zoom: f64) {
        let tol = 8.0 / zoom;
        let n = num::to_usize((a.dist(b) / (tol * 0.8)).ceil()).max(1);
        let mut found: Vec<Id> = Vec::new();
        for i in 0..=n {
            let p = a.lerp(b, num::f64_of(i) / num::f64_of(n));
            if let Some(idx) = self.pick_at(p, tol) {
                let obj = &self.ed.page().objects[idx];
                if !self.ed.page().is_locked(obj) {
                    found.push(obj.id.clone());
                }
            }
        }
        if let Some(Drag::Erase { hit, .. }) = &mut self.drag {
            for id in found {
                if !hit.contains(&id) {
                    hit.push(id);
                }
            }
        }
    }

    /* ----------------------------------------------- Pendant le geste */

    /// Turns a rectangle into a frame, or back into a plain rectangle (one undo step).
    pub fn set_frame(&mut self, id: &Id, on: bool) {
        if self.view_only() {
            return self.toast(&t("You have read-only access: this change was refused."));
        }
        let page = self.ed.page();
        let Some(o) = page.get(id) else { return };
        if page.is_locked(o) || !matches!(&o.kind, Kind::Box(b) if b.geom == BoxGeom::Rect) {
            return self.toast(&t("The frame was not changed: the object is locked or is not a rectangle."));
        }
        self.ed.update(id, |o| {
            if let Kind::Box(b) = &mut o.kind {
                b.is_frame = on;
            }
        });
    }

    /// `ids` and what the frames among them carry (see `Page::frame_contents`): what a duplicate or a copy takes, and, without the locked
    /// objects, what a move takes.
    #[must_use]
    pub fn with_frame_contents(&self, ids: &[Id], with_locked: bool) -> Vec<Id> {
        let mut all = ids.to_vec();
        all.extend(self.ed.page().frame_contents(ids, with_locked));
        all
    }

    fn move_objects(&mut self, orig: &[Object], start: Pt, w: Pt, shift: bool) {
        let mut d = w - start;
        if shift {
            if d.x.abs() > d.y.abs() { d.y = 0.0 } else { d.x = 0.0 }
        }
        if self.snap
            && let Some(r) = orig.iter().map(|o| self.ed.page().bounds(o)).reduce(|a, b| a.union(&b))
        {
            let g = f64::from(crate::render::GRID);
            let s = snap_point(Pt::new(r.x + d.x, r.y + d.y), g);
            d = Pt::new(s.x - r.x, s.y - r.y);
        }
        let moved_objs: Vec<Object> = orig
            .iter()
            .map(|o| {
                let mut c = o.clone();
                c.translate(d);
                c
            })
            .collect();
        self.set_live(&moved_objs);
    }

    fn resize_object(&mut self, first: &Object, orig_frame: &Frame, handle: Handle, w: Pt, shift: bool) {
        let ratio = shift || matches!(&first.kind, Kind::Image(_)) || matches!(&first.kind, Kind::Box(b) if b.geom == BoxGeom::Text);
        let nf = resize_frame(orig_frame, handle, w, ratio, MIN_SIZE);
        let mut o = first.clone();
        match &mut o.kind {
            Kind::Box(b) => {
                b.frame = nf;
                if b.geom == BoxGeom::Text {
                    b.label.size = (b.label.size * nf.h / orig_frame.h.max(1.0)).max(6.0);
                    b.fit(&self.measurer);
                    b.frame.x = nf.x;
                    b.frame.y = nf.y;
                }
            }
            Kind::Image(i) => i.frame = nf,
            Kind::Table(t) => {
                let (sx, sy) = (nf.w / orig_frame.w.max(1.0), nf.h / orig_frame.h.max(1.0));
                if let Kind::Table(ot) = &first.kind {
                    t.col_w = ot.col_w.iter().map(|c| (c * sx).max(20.0)).collect();
                    t.row_h = ot.row_h.iter().map(|r| (r * sy).max(16.0)).collect();
                }
                t.origin = Pt::new(nf.x, nf.y);
            }
            _ => {}
        }
        self.set_live(&[o]);
    }

    fn rotate_objects(&mut self, orig: &[Object], center: Pt, a0: f64, w: Pt, shift: bool) {
        let a = rotation_toward(center, w);
        let mut da = a - a0;
        if shift {
            let base = match orig {
                [o] => o.frame().map_or(0.0, |f| f.angle),
                _ => 0.0,
            };
            da = snap_angle(base + da, std::f64::consts::PI / 12.0) - base;
        }
        let objs: Vec<Object> = orig
            .iter()
            .map(|o| {
                let mut c = o.clone();
                c.rotate_about(center, da);
                c
            })
            .collect();
        self.set_live(&objs);
    }

    fn move_drag(&mut self, cam: &Cam, w: Pt, shift: bool, alt: bool) {
        let Some(drag) = self.drag.take() else { return };
        let zoom = f64::from(cam.zoom);
        let drag = match drag {
            Drag::Move { start, orig, mut moved, collapse_to } => {
                if !moved && start.dist(w) * zoom < 3.0 {
                    self.drag = Some(Drag::Move { start, orig, moved, collapse_to });
                    return;
                }
                moved = true;
                self.move_objects(&orig, start, w, shift);
                Drag::Move { start, orig, moved, collapse_to }
            }
            Drag::Resize { handle, orig, orig_frame, orig_rect, single_frame } => {
                if single_frame {
                    if let Some(first) = orig.first() {
                        self.resize_object(first, &orig_frame, handle, w, shift);
                    }
                } else {
                    let nr = resize_rect(orig_rect, handle, w, shift, MIN_SIZE);
                    let mut objs = orig.clone();
                    scale_objects(&mut objs, orig_rect, nr);
                    self.set_live(&objs);
                }
                Drag::Resize { handle, orig, orig_frame, orig_rect, single_frame }
            }
            Drag::Rotate { center, a0, orig } => {
                self.rotate_objects(&orig, center, a0, w, shift);
                Drag::Rotate { center, a0, orig }
            }
            Drag::Endpoint { orig, is_start, from, moved } => {
                let moved = moved || from.dist(w) * zoom >= CLICK_SLOP;
                if !moved {
                    self.drag = Some(Drag::Endpoint { orig, is_start, from, moved });
                    return;
                }
                let target = self.aimed_target(w);
                let mut o = orig.clone();
                if let Kind::Connector(c) = &mut o.kind {
                    let other_free = if is_start { &c.end } else { &c.start };
                    let mut p = w;
                    if let (true, End::Free { at }) = (shift && target.is_none(), other_free) {
                        p = constrain_angle(*at, w, std::f64::consts::PI / 12.0);
                    } else if self.snap && target.is_none() {
                        p = snap_point(w, f64::from(crate::render::GRID));
                    }
                    let end = match target {
                        Some(t) => self.anchored_end(t, w),
                        None => End::free(p),
                    };
                    if is_start { c.start = end } else { c.end = end }
                }
                self.set_live(&[o]);
                Drag::Endpoint { orig, is_start, from, moved }
            }
            Drag::Via { orig, idx, inserted } => {
                let mut o = orig.clone();
                let p = if self.snap { snap_point(w, f64::from(crate::render::GRID)) } else { w };
                if let Kind::Connector(c) = &mut o.kind {
                    if inserted {
                        c.via.insert(idx.min(c.via.len()), p);
                    } else if let Some(v) = c.via.get_mut(idx) {
                        *v = p;
                    }
                }
                self.set_live(&[o]);
                Drag::Via { orig, idx, inserted }
            }
            Drag::Marquee { start, base } => {
                let r = Rect::from_corners(start, w);
                let ids = self.rect_select(r, w.x >= start.x);
                let mut sel = base.clone();
                sel.extend(ids);
                self.sel = self.ed.page().expand_groups(&sel);
                Drag::Marquee { start, base }
            }
            Drag::Draw { mut pts, mut pressures, mut has_force } => {
                if pts.last().is_none_or(|l| l.dist(w) * zoom >= 1.2) {
                    pts.push(w);
                    pressures.push(self.pen_force.unwrap_or(0.5));
                    has_force |= self.pen_force.is_some();
                }
                Drag::Draw { pts, pressures, has_force }
            }
            Drag::Create { tool, start, start_target, start_anchor } => {
                self.draft = self.make_draft(tool, (start, start_target.as_ref(), start_anchor), w, shift, alt);
                Drag::Create { tool, start, start_target, start_anchor }
            }
            Drag::Erase { hit, last } => {
                self.drag = Some(Drag::Erase { hit, last: w });
                self.erase_at(last, w, zoom);
                return;
            }
            Drag::Pan { from, view } => {
                let _ = (from, view);
                Drag::Pan { from, view }
            }
        };
        self.drag = Some(drag);
    }

    /// The end of an arrow released on `target` at `at`: fixed at a landmark or a point of the outline when that is where it was released,
    /// automatic when it was released in the middle of the shape (see `inkboard_core::connector::pick_anchor`).
    /// The shape an arrow end released at `at` would attach to: the same margin on the screen at every zoom, and never the shape the
    /// arrow starts from or the arrow being edited. The preview and the release both ask this.
    pub(crate) fn aimed_target(&self, at: Pt) -> Option<Id> {
        let exclude: Vec<Id> = match &self.drag {
            Some(Drag::Create { start_target, .. }) => start_target.iter().cloned().collect(),
            Some(Drag::Endpoint { orig, .. }) => vec![orig.id.clone()],
            _ => Vec::new(),
        };
        self.ed.page().attach_target(at, 4.0 / self.ed.page().view.zoom, &exclude)
    }

    fn anchored_end(&self, target: Id, at: Pt) -> End {
        let wpp = 1.0 / self.ed.page().view.zoom;
        let anchor = self.ed.page().get(&target).map_or(Anchor::Auto, |o| pick_anchor(o, at, wpp));
        End::bound_at(target, anchor)
    }

    /// What to show while an arrow end is dragged over `target` at `at`: its landmarks and the point the end would be fixed at (none when
    /// it would be automatic), in world coordinates.
    pub(crate) fn anchor_preview(&self, target: &Id, at: Pt) -> Option<(Vec<Pt>, Option<Pt>)> {
        let o = self.ed.page().get(target)?;
        let f = o.frame()?;
        let outline = match &o.kind {
            Kind::Box(b) => b.geom.outline(),
            _ => inkboard_core::model::Outline::Rect,
        };
        let world = |fx: f64, fy: f64| f.to_world(Pt::new((fx - 0.5) * f.w, (fy - 0.5) * f.h));
        let marks = landmarks(outline).into_iter().map(|(fx, fy)| world(fx, fy)).collect();
        let plan = match pick_anchor(o, at, 1.0 / self.ed.page().view.zoom) {
            Anchor::Frac { fx, fy } => Some(world(fx, fy)),
            Anchor::Auto => None,
        };
        Some((marks, plan))
    }

    fn make_draft(&self, tool: Tool, (start, start_target, start_anchor): (Pt, Option<&Id>, Anchor), w: Pt, shift: bool, alt: bool) -> Option<Object> {
        let cur = if self.snap { snap_point(w, f64::from(crate::render::GRID)) } else { w };
        match tool {
            Tool::Line | Tool::Arrow => {
                let target = self.aimed_target(w);
                let s = start_target.cloned().map_or(End::free(start), |t| End::bound_at(t, start_anchor));
                let end = match target {
                    Some(t) => self.anchored_end(t, w),
                    None => End::free(if shift { constrain_angle(start, cur, std::f64::consts::PI / 12.0) } else { cur }),
                };
                Some(self.connector_object(tool, s, end))
            }
            Tool::Shape(_) | Tool::Sticky | Tool::Table | Tool::Text => {
                let mut d = cur - start;
                if shift {
                    let m = d.x.abs().max(d.y.abs());
                    d = Pt::new(m.copysign(d.x), m.copysign(d.y));
                }
                let r = if alt {
                    Rect::new(start.x - d.x.abs(), start.y - d.y.abs(), d.x.abs() * 2.0, d.y.abs() * 2.0)
                } else {
                    Rect::from_corners(start, start + d)
                };
                (matches!(tool, Tool::Shape(_) | Tool::Sticky)).then(|| self.box_object(tool, r))
            }
            _ => None,
        }
    }

    fn connector_object(&self, tool: Tool, start: End, end: End) -> Object {
        let mut c = Connector::new(start, end);
        c.route = self.route;
        c.head_end = if tool == Tool::Arrow { Arrowhead::Triangle } else { Arrowhead::None };
        Object::new(Kind::Connector(c), Style { fill: None, width: self.style.width.clamp(2.0, 8.0), ..self.style.clone() })
    }

    fn box_object(&self, tool: Tool, r: Rect) -> Object {
        let (geom, style, align) = match tool {
            Tool::Sticky => {
                (BoxGeom::Sticky, Style { fill: Some(self.style.fill.unwrap_or(style::NOTE_YELLOW)), width: 0.0, ..self.style.clone() }, Align::Center)
            }
            Tool::Text => (BoxGeom::Text, Style { width: 0.0, fill: None, ..self.style.clone() }, Align::Left),
            Tool::Shape(g) => (g, self.style.clone(), Align::Center),
            _ => (BoxGeom::Rect, self.style.clone(), Align::Center),
        };
        Object::new_box(geom, Frame::from_rect(r), style, Label { align, ..self.label.clone() })
    }

    /* ----------------------------------------------- Fin de geste */

    fn release(&mut self, cam: &Cam, w: Pt, shift: bool) {
        let Some(drag) = self.drag.take() else { return };
        let zoom = f64::from(cam.zoom);
        match drag {
            Drag::Move { orig, moved, collapse_to, start } => {
                let _ = start;
                if moved {
                    self.commit_live(&orig);
                } else if let (Some(id), false) = (collapse_to, shift) {
                    self.select_with_groups(&[id]);
                }
            }
            Drag::Resize { orig, .. } | Drag::Rotate { orig, .. } => self.commit_live(&orig),
            Drag::Endpoint { moved: false, .. } | Drag::Marquee { .. } | Drag::Pan { .. } => {}
            Drag::Endpoint { orig, .. } | Drag::Via { orig, .. } => self.commit_live(std::slice::from_ref(&orig)),
            Drag::Draw { pts, pressures, has_force } => {
                let hl = self.tool == Tool::Highlighter;
                let eps = 0.45 / zoom;
                // simplification: keep the indices so that each pressure follows its point
                let keep = if pts.len() > 2 { inkboard_core::geom::rdp_indices(&pts, eps) } else { (0..pts.len()).collect() };
                let mut p: Vec<Pt> = keep.iter().map(|i| pts[*i]).collect();
                let mut pr: Vec<f32> = keep.iter().map(|i| pressures[*i]).collect();
                if p.len() == 1 {
                    p.push(p[0]);
                    pr.push(pr[0]);
                }
                let style = Style { fill: None, dash: Dash::Solid, ..self.style.clone() };
                let mut o = if has_force && !hl { Object::new_pen_with_pressure(p, pr, false, style) } else { Object::new_pen(p, hl, style) };
                if !hl && let Kind::Pen(pen) = &mut o.kind {
                    pen.head_end = self.pen_head;
                }
                self.ed.insert(o);
            }
            Drag::Erase { hit, .. } => {
                if !hit.is_empty() {
                    self.ed.remove(&hit);
                    self.sel.retain(|s| !hit.contains(s));
                }
            }
            Drag::Create { tool, start, start_target, start_anchor } => {
                self.draft = None;
                self.finish_create(tool, (start, start_target, start_anchor), w, shift);
            }
        }
    }

    fn finish_create(&mut self, tool: Tool, (start, start_target, start_anchor): (Pt, Option<Id>, Anchor), w: Pt, shift: bool) {
        let end_pt = if self.snap { snap_point(w, f64::from(crate::render::GRID)) } else { w };
        let dragged = start.dist(end_pt) > 6.0;
        let new_id: Option<Id> = match tool {
            Tool::Line | Tool::Arrow => {
                let target = self.aimed_target(w);
                let had_start = start_target.is_some();
                let s = start_target.map_or(End::free(start), |t| End::bound_at(t, start_anchor));
                let e = match target.clone() {
                    Some(t) => self.anchored_end(t, w),
                    None => End::free(if shift { constrain_angle(start, end_pt, std::f64::consts::PI / 12.0) } else { end_pt }),
                };
                (dragged || (had_start && target.is_some())).then(|| self.ed.insert(self.connector_object(tool, s, e)))
            }
            Tool::Table => {
                let t = Table::new(Pt::new(start.x - 210.0, start.y - 66.0), 3, 3);
                Some(self.ed.insert(Object::new(Kind::Table(t), Style { width: 2.0, fill: None, ..self.style.clone() })))
            }
            Tool::Text => {
                let o = self.box_object(Tool::Text, Rect::new(start.x, start.y - self.label.size * 0.65, 12.0, self.label.size * 1.3));
                Some(self.ed.insert(o))
            }
            Tool::Shape(_) | Tool::Sticky => {
                let (dw, dh) = match tool {
                    Tool::Sticky => (200.0, 200.0),
                    Tool::Shape(BoxGeom::Triangle) => (140.0, 120.0),
                    Tool::Shape(BoxGeom::Diamond) => (150.0, 120.0),
                    _ => (150.0, 100.0),
                };
                let r = match &self.draft_rect(tool, start, end_pt, shift) {
                    Some(r) if r.w >= 6.0 || r.h >= 6.0 => *r,
                    _ => Rect::new(start.x - dw / 2.0, start.y - dh / 2.0, dw, dh),
                };
                let r = if tool == Tool::Sticky { Rect::new(r.x, r.y, r.w.max(80.0), r.h.max(80.0)) } else { Rect::new(r.x, r.y, r.w.max(6.0), r.h.max(6.0)) };
                Some(self.ed.insert(self.box_object(tool, r)))
            }
            _ => None,
        };
        if let Some(id) = new_id {
            self.sel = vec![id.clone()];
            if matches!(tool, Tool::Text | Tool::Sticky | Tool::Shape(_)) {
                self.start_editing(&id, None);
                if let Some(e) = &mut self.editing {
                    e.fresh = tool == Tool::Text;
                }
            }
            if !self.tool_lock {
                self.tool = Tool::Select;
            } else if !matches!(tool, Tool::Text | Tool::Sticky | Tool::Shape(_)) {
                self.sel.clear();
            }
        }
    }

    fn draft_rect(&self, tool: Tool, start: Pt, end: Pt, shift: bool) -> Option<Rect> {
        self.make_draft(tool, (start, None, Anchor::Auto), end, shift, false).and_then(|o| o.frame().map(|f| f.rect()))
    }

    /* ----------------------------------------------- Texte */

    /// Inserts images chosen in a dialog, at the center of the view.
    pub fn insert_images_dialog(&mut self) {
        // in a browser the picked images arrive later (see `App::poll_platform`)
        let files = crate::platform::pick_images();
        let c = self.view_center();
        self.insert_image_files(&files, c);
    }

    pub fn insert_image_files(&mut self, files: &[std::path::PathBuf], at: Pt) {
        let items = files.iter().filter_map(|f| Some((f.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase), std::fs::read(f).ok()?))).collect();
        self.insert_image_bytes(items, at);
    }

    /// Inserts images given as (lowercase extension, content): a browser hands over bytes, never a path.
    pub fn insert_image_bytes(&mut self, items: Vec<(Option<String>, Vec<u8>)>, at: Pt) {
        let mut ids = Vec::new();
        for (i, (ext, bytes)) in items.into_iter().enumerate() {
            // a vector image stays sharp at any size: it may be shown larger than its natural size (an icon-sized SVG is enlarged)
            let (w, h, mime, max_k) = if ext.as_deref() == Some("svg") {
                if let Some((w, h)) = std::str::from_utf8(&bytes).ok().and_then(inkboard_icons::svg_dimensions).filter(|(w, h)| *w > 0.0 && *h > 0.0) {
                    (w, h, "image/svg+xml", 50.0)
                } else {
                    self.toast(&t("Unreadable image"));
                    continue;
                }
            } else {
                let Ok(img) = image::load_from_memory(&bytes) else {
                    self.toast(&t("Unreadable image"));
                    continue;
                };
                let mime = match ext.as_deref() {
                    Some("jpg" | "jpeg") => "image/jpeg",
                    Some("gif") => "image/gif",
                    Some("webp") => "image/webp",
                    _ => "image/png",
                };
                (f64::from(img.width()), f64::from(img.height()), mime, 1.0)
            };
            let k = (480.0 / w).min(360.0 / h).min(max_k);
            let aid = self.ed.doc.add_asset(mime, bytes);
            let off = 24.0 * num::f64_of(i);
            let frame = Frame::new(at.x - w * k / 2.0 + off, at.y - h * k / 2.0 + off, w * k, h * k);
            ids.push(self.ed.insert(Object::new(
                Kind::Image(ImageObj { frame, asset: aid, latex: None, mono: false, recolor: Vec::new() }),
                Style { width: 0.0, fill: None, ..Style::default() },
            )));
        }
        if !ids.is_empty() {
            self.sel = ids;
            self.tool = Tool::Select;
        }
    }
}

/// Is this file an image the board can show (by its extension)?
pub fn is_image_file(f: &std::path::Path) -> bool {
    f.extension().and_then(|e| e.to_str()).is_some_and(|e| ["png", "jpg", "jpeg", "gif", "webp", "svg"].contains(&e.to_ascii_lowercase().as_str()))
}

fn canvas_pointer(app: &mut App, ctx: &egui::Context, resp: &egui::Response, rect: egui::Rect, cam: &mut Cam) {
    // ---- pointer
    let (pressed, down, released, middle, secondary, dbl, pos, alt, shift, ctrl) = ctx.input(|i| {
        (
            i.pointer.button_pressed(PointerButton::Primary),
            i.pointer.button_down(PointerButton::Primary),
            i.pointer.button_released(PointerButton::Primary),
            i.pointer.button_pressed(PointerButton::Middle),
            i.pointer.button_pressed(PointerButton::Secondary),
            i.pointer.button_double_clicked(PointerButton::Primary),
            i.pointer.interact_pos(),
            i.modifiers.alt,
            i.modifiers.shift,
            i.modifiers.command,
        )
    });
    let inside = resp.contains_pointer();
    let editing_now = app.editing.is_some();
    if (pressed || middle) && inside {
        crate::presence::follow(app, None); // acting on the board ends the following of somebody's view
    }
    if let Some(sp) = pos {
        let w = cam.w(sp);
        // a press on the badge of a linked object opens its page: it starts no move, no selection and no drawing
        let now = ctx.input(|i| i.time);
        let eligible = pressed && inside && !middle && !app.space_down && app.drag.is_none() && matches!(app.tool, Tool::Select | Tool::Hand);
        let badge_press = if eligible { crate::links_ui::press(app, cam, sp, now, alt) } else { None };
        let on_badge = badge_press.is_some();
        if let Some(press) = badge_press {
            press.apply(app);
        } else if (pressed || middle) && inside && !editing_now && app.drag.is_none() {
            if middle || app.space_down || app.tool == Tool::Hand {
                app.drag = Some(Drag::Pan { from: sp, view: app.ed.page().view });
            } else {
                app.press_tool(cam, sp, w, shift, alt, ctrl);
            }
        } else if pressed && editing_now && inside {
            app.commit_editing();
        }
        if secondary && inside {
            app.ctx_pos = w;
        }
        if secondary
            && inside
            && let Some(i) = app.pick_at(w, 6.0 / f64::from(cam.zoom))
        {
            let id = app.ed.page().objects[i].id.clone();
            if !app.sel.contains(&id) {
                app.select_with_groups(&[id]);
            }
        }
        if dbl
            && inside
            && !on_badge
            && !crate::links_ui::just_jumped(app, now)
            && (app.drag.is_none() || matches!(app.drag, Some(Drag::Move { moved: false, .. } | Drag::Marquee { .. })))
        {
            app.drag = None;
            handle_double_click(app, cam, w);
        }
        if let Some(Drag::Pan { from, view }) = &app.drag {
            let d = sp - *from;
            let v = *view;
            if down || ctx.input(|i| i.pointer.button_down(PointerButton::Middle)) {
                app.set_view(View { x: v.x + f64::from(d.x), y: v.y + f64::from(d.y), zoom: v.zoom });
                *cam = Cam { origin: rect.min + vec2(num::f32(v.x + f64::from(d.x)), num::f32(v.y + f64::from(d.y))), zoom: cam.zoom };
            }
        }
        if app.drag.is_some() && !matches!(app.drag, Some(Drag::Pan { .. })) && down {
            app.move_drag(cam, w, shift, alt);
        }
        if released || (!down && !ctx.input(|i| i.pointer.button_down(PointerButton::Middle)) && app.drag.is_some()) {
            if matches!(app.drag, Some(Drag::Pan { .. })) {
                app.drag = None;
            } else {
                app.release(cam, w, shift);
            }
        }
        // cursor
        if inside && app.drag.is_none() && app.editing.is_none() {
            let icon = match app.tool {
                Tool::Select => match app.hit_handle(cam, sp) {
                    Some(HandleKind::Resize(h)) => match h {
                        Handle::N | Handle::S => CursorIcon::ResizeVertical,
                        Handle::E | Handle::W => CursorIcon::ResizeHorizontal,
                        Handle::NE | Handle::SW => CursorIcon::ResizeNeSw,
                        _ => CursorIcon::ResizeNwSe,
                    },
                    Some(HandleKind::Rotate) => CursorIcon::Grab,
                    Some(_) => CursorIcon::Crosshair,
                    None => match app.pick_at(w, 6.0 / f64::from(cam.zoom)) {
                        Some(i) if app.sel.contains(&app.ed.page().objects[i].id) => CursorIcon::Move,
                        _ => CursorIcon::Default,
                    },
                },
                Tool::Hand => CursorIcon::Grab,
                Tool::Text => CursorIcon::Text,
                _ => CursorIcon::Crosshair,
            };
            ctx.set_cursor_icon(if app.space_down { CursorIcon::Grab } else { icon });
        } else if matches!(app.drag, Some(Drag::Pan { .. })) {
            ctx.set_cursor_icon(CursorIcon::Grabbing);
        }
    }
}

/// Draws the canvas and handles the user's input.
#[allow(clippy::too_many_lines, reason = "one frame of the canvas, in the order it is drawn")]
pub fn canvas(app: &mut App, ui: &mut egui::Ui) {
    let rect = ui.available_rect_before_wrap();
    let (resp, painter) = ui.allocate_painter(rect.size(), Sense::click_and_drag());
    app.canvas_size = (rect.width(), rect.height());
    app.canvas_rect = rect;
    if app.fit_pending {
        app.fit_view(false);
        app.fit_pending = false;
    }
    if app.fit_selection_next {
        app.fit_view(true);
        app.fit_selection_next = false;
    }
    let ctx = ui.ctx().clone();
    app.refresh_caches();
    let view = app.ed.page().view;
    let mut cam = Cam { origin: rect.min + vec2(num::f32(view.x), num::f32(view.y)), zoom: num::f32(view.zoom) };

    // ---- zoom / scrolling
    let (scroll, zoom_d, mods, ptr) = ctx.input(|i| (i.raw_scroll_delta, i.zoom_delta(), i.modifiers, i.pointer.hover_pos()));
    if let (true, Some(p)) = (resp.hovered(), ptr) {
        let factor = if (zoom_d - 1.0).abs() > 1e-4 {
            zoom_d
        } else if scroll.y != 0.0 && !mods.shift && !mods.alt {
            (scroll.y * 0.0015).exp()
        } else {
            1.0
        };
        if (factor - 1.0).abs() > 1e-4 {
            let nz = (cam.zoom * factor).clamp(0.05, 8.0);
            let k = nz / cam.zoom;
            let o = p - (p - cam.origin) * k;
            app.set_view(View { x: f64::from(o.x - rect.min.x), y: f64::from(o.y - rect.min.y), zoom: f64::from(nz) });
            let (v, now, pressed) = (app.ed.page().view, ctx.input(|i| i.time), ctx.input(|i| i.pointer.any_down()));
            if !pressed {
                let moved = Cam { origin: rect.min + vec2(num::f32(v.x), num::f32(v.y)), zoom: num::f32(v.zoom) };
                crate::links_ui::zoom_gesture(app, &moved, p, factor > 1.0, now);
            }
        } else if mods.shift || mods.alt {
            let d = if mods.shift { vec2(scroll.y, 0.0) } else { vec2(0.0, scroll.y) } + vec2(scroll.x, 0.0);
            let v = app.ed.page().view;
            app.set_view(View { x: v.x + f64::from(d.x), y: v.y + f64::from(d.y), zoom: v.zoom });
        }
        let v = app.ed.page().view;
        cam = Cam { origin: rect.min + vec2(num::f32(v.x), num::f32(v.y)), zoom: num::f32(v.zoom) };
    }

    // ---- pen pressure: touch events carry the force (0..1) when the hardware provides it
    ctx.input(|i| {
        for e in &i.events {
            if let egui::Event::Touch { phase, force, .. } = e {
                match phase {
                    egui::TouchPhase::Start | egui::TouchPhase::Move => app.pen_force = force.or(app.pen_force),
                    egui::TouchPhase::End | egui::TouchPhase::Cancel => app.pen_force = None,
                }
            }
        }
    });

    canvas_pointer(app, &ctx, &resp, rect, &mut cam);
    // ---- drawing
    let dark = app.ed.doc.background.preset.is_dark();
    let (r, g, b) = app.ed.doc.background.preset.rgb();
    let mut ghost: Vec<Id> = match &app.drag {
        Some(Drag::Erase { hit, .. }) => hit.clone(),
        _ => Vec::new(),
    };
    // objects somebody else is moving: the board's version fades, theirs is drawn over it below
    ghost.extend(app.agent.remote.ghosts.keys().cloned());
    let editing_id = app.editing.as_ref().map(|e| e.id.clone());
    // deep zoom: never while something else is under way (see `zoom_blocked`)
    let deep_on = app.links.zoom_into && !crate::links_ui::zoom_blocked(app);
    {
        let page = app.ed.page();
        let fresh = !app.objects_moving();
        let mut rd = Renderer {
            painter: &painter,
            cam,
            dark,
            doc: &app.ed.doc,
            page,
            measurer: &app.measurer,
            textures: &mut app.textures,
            bg: Color32::from_rgb(r, g, b),
            ids: Some(&app.caches.ids),
            index: if fresh { app.caches.spatial.as_ref() } else { None },
            deep: deep_on.then(|| crate::deep_zoom::Deep {
                window: app.canvas_rect,
                now: ctx.input(|i| i.time),
                state: &app.links.previews,
                revision: app.ed.revision(),
                stack: Vec::new(),
            }),
        };
        rd.background(rect);
        let moving: Vec<&inkboard_core::Object> =
            app.agent.remote.ghosts.values().filter(|g| page.index_of(&g.object.id).is_some()).map(|g| &g.object).collect();
        rd.page(rect, editing_id.as_ref(), &ghost, &moving);
    }
    if app.links.previews.borrow_mut().end_frame() {
        ctx.request_repaint();
    }
    draw_overlay(app, &painter, &cam, dark);
    crate::links_ui::paint(app, ui, &painter, &cam);
    crate::links_ui::paint_transition(app, &ctx, &painter, rect, Color32::from_rgb(r, g, b));
    laser_trail(app, &painter, &ctx, if resp.contains_pointer() { ptr } else { None });
    app.agent.paint(&painter, &cam, &ctx, app.ed.page());
    crate::rich_edit::draw_text_editor(app, ui, &cam);
    let _ = rect;

    // ---- context menu
    resp.context_menu(|ui| {
        if app.sel.is_empty() {
            crate::chrome::canvas_menu(app, ui);
        } else {
            crate::chrome::selection_menu(app, ui);
        }
    });
}

fn handle_double_click(app: &mut App, cam: &Cam, w: Pt) {
    let tol = 6.0 / f64::from(cam.zoom);
    if let Some(i) = app.pick_at(w, tol) {
        let o = app.ed.page().objects[i].clone();
        match &o.kind {
            Kind::Box(_) | Kind::Connector(_) => {
                app.sel = vec![o.id.clone()];
                app.start_editing(&o.id, None);
            }
            Kind::Table(t) => {
                let cell = t.cell_at(w);
                app.sel = vec![o.id.clone()];
                app.start_editing(&o.id, cell);
            }
            _ => {}
        }
    } else {
        let t = app.box_object(Tool::Text, Rect::new(w.x, w.y - app.label.size * 0.65, 12.0, app.label.size * 1.3));
        let id = app.ed.insert(t);
        app.sel = vec![id.clone()];
        app.start_editing(&id, None);
        if let Some(e) = &mut app.editing {
            e.fresh = true;
        }
    }
}

fn draw_overlay(app: &mut App, painter: &egui::Painter, cam: &Cam, dark: bool) {
    let accent = Color32::from_rgb(0x5b, 0x7c, 0xfa);
    let page = app.ed.page();
    // draft being created
    if let Some(d) = &app.draft {
        let (r, g, b) = app.ed.doc.background.preset.rgb();
        let mut rd = Renderer {
            painter,
            cam: *cam,
            dark,
            doc: &app.ed.doc,
            page,
            measurer: &app.measurer,
            textures: &mut app.textures,
            bg: Color32::from_rgb(r, g, b),
            ids: None,
            index: None,
            deep: None,
        };
        rd.draw_one(d);
    }
    // preview of a connector being created / edited: target aimed at
    let hover_target = match (&app.drag, app.ed.page()) {
        (Some(Drag::Create { tool: Tool::Line | Tool::Arrow, .. } | Drag::Endpoint { .. }), _) => {
            let p = painter.ctx().input(|i| i.pointer.hover_pos());
            p.and_then(|p| app.aimed_target(cam.w(p)))
        }
        _ => None,
    };
    if let Some(id) = hover_target
        && let Some(f) = app.ed.page().get(&id).and_then(Object::frame)
    {
        let pts: Vec<Pos2> = f.corners().iter().map(|p| cam.s(*p)).collect();
        painter.add(Shape::closed_line(pts, Stroke::new(2.0_f32, accent)));
        // the landmarks of the shape, and the point the end would be fixed at
        if let Some(pointer) = painter.ctx().input(|i| i.pointer.hover_pos())
            && let Some((marks, plan)) = app.anchor_preview(&id, cam.w(pointer))
        {
            for m in marks {
                painter.circle(cam.s(m), 3.0, accent.gamma_multiply(0.35), Stroke::new(1.0_f32, accent));
            }
            if let Some(p) = plan {
                painter.circle(cam.s(p), 6.0, accent, Stroke::new(2.0_f32, Color32::WHITE));
            }
        }
    }
    draw_selection(app, painter, cam, accent);
    // stroke being drawn
    if let Some(Drag::Draw { pts, pressures, has_force }) = &app.drag {
        let hl = app.tool == Tool::Highlighter;
        let style = Style { fill: None, dash: Dash::Solid, ..app.style.clone() };
        let mut o = if *has_force && !hl && pts.len() >= 2 {
            Object::new_pen_with_pressure(pts.clone(), pressures.clone(), false, style)
        } else {
            Object::new_pen(pts.clone(), hl, style)
        };
        if !hl && let Kind::Pen(pen) = &mut o.kind {
            pen.head_end = app.pen_head;
        }
        let (r, g, b) = app.ed.doc.background.preset.rgb();
        let page = app.ed.page();
        let mut rd = Renderer {
            painter,
            cam: *cam,
            dark,
            doc: &app.ed.doc,
            page,
            measurer: &app.measurer,
            textures: &mut app.textures,
            bg: Color32::from_rgb(r, g, b),
            ids: None,
            index: None,
            deep: None,
        };
        rd.draw_one(&Object {
            kind: if pts.len() < 2 {
                Kind::Pen(PenObj {
                    pts: std::sync::Arc::new(vec![pts[0], pts[0]]),
                    highlighter: hl,
                    pressures: None,
                    head_end: if hl { Arrowhead::None } else { app.pen_head },
                })
            } else {
                o.kind.clone()
            },
            ..o
        });
    }
}

/// Selection outlines, handles and the rubber band.
fn draw_selection(app: &App, painter: &egui::Painter, cam: &Cam, accent: Color32) {
    let page = app.ed.page();
    for o in page.objects.iter().filter(|o| app.sel.contains(&o.id)) {
        let corners: Vec<Pos2> = if let Some(f) = o.frame() {
            f.corners().iter().map(|p| cam.s(*p)).collect()
        } else {
            let r = cam.rect_s(page.bounds(o));
            vec![r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom()]
        };
        let locked = page.is_locked(o);
        painter.add(Shape::closed_line(corners, Stroke::new(1.5_f32, if locked { Color32::GRAY } else { accent })));
    }
    if app.sel.len() > 1
        && let Some(r) = page.bounds_of(&app.sel)
    {
        let sr = cam.rect_s(r);
        painter.add(Shape::dashed_line(
            &[sr.left_top(), sr.right_top(), sr.right_bottom(), sr.left_bottom(), sr.left_top()],
            Stroke::new(1.0_f32, accent),
            5.0,
            4.0,
        ));
    }
    for (kind, p) in app.handles(cam) {
        if matches!(kind, HandleKind::Via(_)) {
            painter.circle(p, 5.0, accent, Stroke::new(1.5_f32, Color32::WHITE));
        } else if matches!(kind, HandleKind::Mid(_)) {
            painter.circle(p, 4.0, accent.gamma_multiply(0.25), Stroke::new(1.0_f32, accent));
        } else if matches!(kind, HandleKind::Rotate | HandleKind::Start | HandleKind::End) {
            // the end of an arrow attached at a chosen place is solid, an automatic one is hollow
            let fixed = matches!(kind, HandleKind::Start | HandleKind::End)
                && page
                    .get(&app.sel[0])
                    .is_some_and(|o| matches!(&o.kind, Kind::Connector(c) if if kind == HandleKind::Start { c.start.is_fixed() } else { c.end.is_fixed() }));
            painter.circle(p, 5.5, if fixed { accent } else { Color32::WHITE }, Stroke::new(1.5_f32, accent));
        } else {
            painter.rect(egui::Rect::from_center_size(p, vec2(9.0, 9.0)), 1.0, Color32::WHITE, Stroke::new(1.5_f32, accent), egui::StrokeKind::Middle);
        }
    }
    if let Some(Drag::Marquee { start, .. }) = &app.drag
        && let Some(p) = painter.ctx().input(|i| i.pointer.hover_pos())
    {
        let r = egui::Rect::from_two_pos(cam.s(*start), p);
        painter.rect(r, 0.0, accent.gamma_multiply(0.12), Stroke::new(1.0_f32, accent), egui::StrokeKind::Middle);
    }
}

/// Lifetime of a point of the laser pointer trail.
const LASER_LIFE: std::time::Duration = std::time::Duration::from_millis(900);

/// Records the pointer position (laser tool) and draws the fading trail.
fn laser_trail(app: &mut App, painter: &egui::Painter, ctx: &egui::Context, hover: Option<Pos2>) {
    let now = crate::platform::Instant::now();
    app.laser.retain(|(_, t)| now.duration_since(*t) < LASER_LIFE);
    if app.tool == Tool::Laser
        && let Some(p) = hover
        && app.laser.last().is_none_or(|(l, _)| l.distance(p) > 1.0)
    {
        app.laser.push((p, now));
    }
    if app.laser.is_empty() {
        return;
    }
    let red = Color32::from_rgb(0xff, 0x2d, 0x2d);
    let alpha = |t: crate::platform::Instant| 1.0 - now.duration_since(t).as_secs_f32() / LASER_LIFE.as_secs_f32();
    for w in app.laser.windows(2) {
        let a = alpha(w[1].1).clamp(0.0, 1.0);
        painter.line_segment([w[0].0, w[1].0], Stroke::new(3.0 + 5.0 * a, red.gamma_multiply(a * 0.45)));
        painter.line_segment([w[0].0, w[1].0], Stroke::new(2.5_f32, red.gamma_multiply(a)));
    }
    if let Some((p, t)) = app.laser.last() {
        let a = alpha(*t).clamp(0.0, 1.0);
        painter.circle_filled(*p, 9.0, red.gamma_multiply(a * 0.3));
        painter.circle_filled(*p, 4.5, red.gamma_multiply(a));
    }
    ctx.request_repaint();
}
